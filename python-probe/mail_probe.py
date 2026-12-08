"""Read-only MPEI OWA HTTP probe. Use only your own authorized mailbox."""
import argparse
import getpass
import hashlib
import json
import os
import re
import sys
import time
from dataclasses import dataclass
from http.cookiejar import Cookie
from pathlib import Path
from urllib.parse import urlencode, urljoin, urlsplit

import httpx
from lxml import html

ORIGIN = 'https://mail.mpei.ru'
ROOT = ORIGIN + '/owa/'
SESSION_URL = ROOT + 'sessiondata.ashx?appcacheclient=0'
MAX_BODY = 5_000_000
REDIRECTS = {301, 302, 303, 307, 308}


class ProbeError(Exception):
    pass


def trusted(url):
    u = urlsplit(url)
    path = u.path.lower()
    if (u.scheme != 'https' or u.netloc.lower() not in ('mail.mpei.ru', 'mail.mpei.ru:443')
            or u.fragment or '%' in path or '\\' in path
            or any(p in ('.', '..') for p in path.split('/'))
            or not (path in ('/cookieauth.dll', '/owa') or path.startswith('/owa/'))):
        raise ProbeError('Untrusted OWA origin or route; stopped.')
    return url


@dataclass
class Reply:
    url: str
    status: int
    body: bytes
    encoding: str | None = None
    location: str | None = None

    def as_json(self):
        try:
            data = json.loads(self.body)
        except (ValueError, UnicodeError):
            raise ProbeError('Expected OWA JSON, received an unexpected response.') from None
        if not isinstance(data, dict):
            raise ProbeError('Unexpected OWA JSON structure.')
        return data


def login_form(reply):
    try:
        doc = html.fromstring(reply.body, parser=html.HTMLParser(no_network=True, encoding=reply.encoding))
    except (ValueError, html.etree.ParserError):
        raise ProbeError('Expected readable login HTML.') from None
    forms = doc.xpath('//form[.//input[@name and translate(@type,"ABCDEFGHIJKLMNOPQRSTUVWXYZ","abcdefghijklmnopqrstuvwxyz")="password"]]')
    if len(forms) != 1:
        raise ProbeError('No unique native password form; no credentials requested.')
    form = forms[0]
    if (form.get('method') or '').lower() != 'post':
        raise ProbeError('Expected POST login form.')
    action = trusted(urljoin(reply.url, form.get('action') or reply.url))
    if urlsplit(action).path.lower() != '/cookieauth.dll':
        raise ProbeError('Unrecognized login endpoint; no credentials submitted.')
    inputs = form.xpath('.//input[@name and not(@disabled)]')
    passwords = [i for i in inputs if i.get('type', '').lower() == 'password']
    users = [i for i in inputs if i.get('type', '').lower() in ('text', 'email', '')]
    preferred = [i for i in users if any(word in i.get('name', '').lower() for word in ('user', 'login', 'account', 'email'))]
    if len(passwords) != 1 or len(preferred or users) != 1:
        raise ProbeError('Ambiguous native credential fields.')
    user, password = (preferred or users)[0], passwords[0]
    extra = []
    for i in inputs:
        if i is user or i is password:
            continue
        kind = i.get('type', '').lower()
        if kind == 'hidden':
            extra.append((i.get('name'), i.get('value', '')))
        elif kind in ('checkbox', 'radio') and 'checked' in i.attrib:
            extra.append((i.get('name'), i.get('value') or 'on'))
    return action, extra, user.get('name'), password.get('name')


def check_exchange(data):
    if not isinstance(data, dict) or data.get('ResponseCode', 'NoError') != 'NoError' or data.get('ResponseClass', 'Success') != 'Success':
        raise ProbeError('Exchange rejected the read-only request.')


def paging(offset, count):
    return {'__type': 'IndexedPageView:#Exchange', 'BasePoint': 'Beginning',
            'Offset': offset, 'MaxEntriesReturned': count}


def folder_body(offset):
    return {'__type': 'FindFolderRequest:#Exchange', 'Traversal': 'Deep',
            'FolderShape': {'__type': 'FolderResponseShape:#Exchange', 'BaseShape': 'AllProperties',
                            'AdditionalProperties': [{'__type': 'ExtendedPropertyUri:#Exchange',
                                                      'PropertyTag': '0x10f4', 'PropertyType': 'Boolean'}]},
            'ParentFolderIds': [{'__type': 'DistinguishedFolderId:#Exchange', 'Id': 'msgfolderroot'}],
            'Paging': paging(offset, 100)}


def inbox_body(count):
    return {'__type': 'FindConversationRequest:#Exchange',
            'ParentFolderId': {'__type': 'TargetFolderId:#Exchange',
                               'BaseFolderId': {'__type': 'DistinguishedFolderId:#Exchange', 'Id': 'inbox'}},
            'ConversationShape': {'__type': 'ConversationResponseShape:#Exchange', 'BaseShape': 'IdOnly'},
            'ShapeName': 'ConversationListView', 'Paging': paging(0, count), 'ViewFilter': 'All',
            'SortOrder': [{'__type': 'SortResults:#Exchange', 'Order': 'Descending',
                           'Path': {'__type': 'PropertyUri:#Exchange', 'FieldURI': 'ConversationLastDeliveryTime'}}]}


class Owa:
    def __init__(self, client):
        self.client = client
        self.auth = None

    def request(self, stage, url, method='GET', headers=None, content=None, follow_get=False, allow_redirect=False, read_body=True, allow_basic_challenge=False):
        for _ in range(8):
            trusted(url)
            start = time.monotonic()
            with self.client.stream(method, url, headers=headers, content=content, auth=self.auth) as response:
                status = response.status_code
                print(f'[{stage}] {method} {response.http_version} {status} ({time.monotonic()-start:.2f}s)', flush=True)
                if (status == 401 and allow_basic_challenge and method == 'GET' and self.auth is None
                        and re.search(r'(?:^|,)\s*Basic(?:\s|,|$)', response.headers.get('WWW-Authenticate', ''), re.I)):
                    return Reply(url, status, b'')
                if status in (401, 403, 429, 440):
                    raise ProbeError(f'HTTP {status}: access refused, expired or rate limited; no automatic retry.')
                if status in REDIRECTS:
                    if not response.headers.get('Location'):
                        raise ProbeError('Redirect missing Location.')
                    target = trusted(urljoin(url, response.headers['Location']))
                    if method == 'POST' and status in (307, 308):
                        raise ProbeError('Refused to replay a POST.')
                    if method == 'GET' and follow_get:
                        url = target
                        continue
                    if allow_redirect:
                        return Reply(url, status, b'', location=target)
                    raise ProbeError('Unexpected redirect (possibly login required); stopped.')
                if not 200 <= status < 300:
                    raise ProbeError(f'HTTP {status}; stopped.')
                body = bytearray()
                if read_body:
                    for chunk in response.iter_bytes():
                        body.extend(chunk)
                        if len(body) > MAX_BODY:
                            raise ProbeError('Response too large; stopped.')
                return Reply(url, status, bytes(body), response.charset_encoding)
        raise ProbeError('Too many redirects.')

    def login(self):
        page = self.request('login page', ROOT, follow_get=True, allow_basic_challenge=True)
        if page.status == 401:
            print('Server requested HTTP Basic authentication over HTTPS.', flush=True)
            account = getpass.getpass('MPEI mail account (hidden): ').strip()
            password = getpass.getpass('Password: ')
            if not account or not password or ':' in account:
                raise ProbeError('Empty or invalid credentials; stopped.')
            self.auth = httpx.BasicAuth(account, password)
            del password
            self.request('Basic authentication', page.url, follow_get=True, read_body=False)
            return self.verify()
        action, extra, user_field, password_field = login_form(page)
        account = getpass.getpass('MPEI mail account (hidden): ').strip()
        password = getpass.getpass('Password: ')
        if not account or not password:
            raise ProbeError('Empty credentials; stopped.')
        # Same flow as the Android implementation: POST once, then prime /owa/.
        fields = extra + [(user_field, account), (password_field, password)]
        self.request('credentials', action, 'POST',
                     headers={'Origin': ORIGIN, 'Referer': page.url, 'Content-Type': 'application/x-www-form-urlencoded'},
                     content=urlencode(fields).encode('ascii'), allow_redirect=True, read_body=False)
        del password, fields
        self.request('landing', ROOT, follow_get=True, read_body=False)
        return self.verify()

    def verify(self, expected=None):
        settings = self.request('session verification', SESSION_URL, 'POST',
                                headers={'Origin': ORIGIN, 'Referer': ROOT, 'Accept': '*/*'},
                                content=b'').as_json().get('owaUserConfig', {})
        if not isinstance(settings, dict) or not isinstance(settings.get('SessionSettings'), dict):
            raise ProbeError('OWA session not verified; login required or unexpected response.')
        session = settings['SessionSettings']
        identity = next((session[key].strip().lower() for key in ('UserPrincipalName', 'UserEmailAddress', 'LogonEmailAddress')
                         if isinstance(session.get(key), str) and session[key].strip()), None)
        if not identity:
            raise ProbeError('Authenticated mailbox identity missing.')
        account = hashlib.sha256(identity.encode('utf-8')).hexdigest()
        if expected is not None and account != expected:
            raise ProbeError('Saved session belongs to a different mailbox; stopped.')
        print('SUCCESS: authenticated mailbox identity verified.', flush=True)
        return account

    def canary(self):
        # Extract the cookie that the jar would send on this exact service URL;
        # preserves cookie path/domain matching, and never prints the token.
        header = self.client.build_request('POST', ROOT + 'service.svc').headers.get('Cookie', '')
        values = {part.split('=', 1)[1] for part in header.split(';')
                  if '=' in part and part.strip().split('=', 1)[0].lower() == 'x-owa-canary'}
        if len(values) != 1 or not next(iter(values)):
            raise ProbeError('Missing or ambiguous X-OWA-CANARY cookie.')
        return next(iter(values))

    def service(self, action, body):
        if action not in ('FindFolder', 'FindConversation'):
            raise ProbeError('Only read-only folder and inbox operations are allowed.')
        action_id = '-5' if action == 'FindConversation' else '-8'
        action_name = 'Browse_All' if action == 'FindConversation' else 'FindFolder'
        url = ROOT + 'service.svc?' + urlencode({'action': action, 'ID': action_id, 'AC': 1})
        envelope = {'__type': action + 'JsonRequest:#Exchange',
                    'Header': {'__type': 'JsonRequestHeaders:#Exchange', 'RequestServerVersion': 'Exchange2013',
                               'TimeZoneContext': {'__type': 'TimeZoneContext:#Exchange',
                                                   'TimeZoneDefinition': {'__type': 'TimeZoneDefinitionType:#Exchange', 'Id': 'Russian Standard Time'}}},
                    'Body': body}
        reply = self.request(action, url, 'POST',
                             headers={'X-OWA-CANARY': self.canary(), 'Action': action,
                                      'X-OWA-ActionName': action_name, 'X-OWA-ActionId': action_id, 'X-OWA-Attempt': '1',
                                      'X-Requested-With': 'XMLHttpRequest', 'Content-Type': 'application/json; charset=UTF-8',
                                      'Accept': '*/*', 'Origin': ORIGIN, 'Referer': ROOT},
                             content=json.dumps(envelope, ensure_ascii=False).encode('utf-8')).as_json()
        data = reply.get('Body')
        check_exchange(data)
        return data

    def folders(self):
        found = {}
        offset = 0
        for _ in range(5):
            data = self.service('FindFolder', folder_body(offset))
            items = data.get('ResponseMessages', {}).get('Items')
            if not isinstance(items, list) or not items:
                raise ProbeError('Missing folder response.')
            first = items[0]
            check_exchange(first)
            root = first.get('RootFolder', {})
            rows = root.get('Folders')
            if not isinstance(rows, list):
                raise ProbeError('Missing folder list.')
            for row in rows:
                if not isinstance(row, dict):
                    continue
                folder_id = row.get('FolderId', {}).get('Id')
                title = row.get('DisplayName')
                if isinstance(folder_id, str) and folder_id and isinstance(title, str) and title:
                    found[folder_id] = title
            if root.get('IncludesLastItemInRange', len(rows) < 100) or not rows:
                break
            next_offset = root.get('IndexedPagingOffset', offset + len(rows))
            if not isinstance(next_offset, int) or next_offset <= offset:
                raise ProbeError('Folder pagination did not advance.')
            offset = next_offset
        print(f'SUCCESS: received {len(found)} folder(s).', flush=True)
        return list(found.values())

    def inbox(self, count=10):
        data = self.service('FindConversation', inbox_body(count))
        rows = data.get('Conversations')
        if not isinstance(rows, list):
            raise ProbeError('Missing inbox conversations.')
        if any(not isinstance(row, dict) or not isinstance(row.get('ConversationId'), dict)
               or not row['ConversationId'].get('Id') for row in rows):
            raise ProbeError('Malformed inbox conversation metadata.')
        total = data.get('TotalConversationsInView', len(rows))
        if not isinstance(total, int):
            total = len(rows)
        unread = sum(row.get('UnreadCount', 0) for row in rows if isinstance(row.get('UnreadCount', 0), int))
        print(f'SUCCESS: received {len(rows)} inbox conversation(s); total={total}, unread messages on page={unread}.', flush=True)
        return rows


def session_path():
    return Path(os.environ['LOCALAPPDATA']) / 'MPEI-Win-Probe' / 'mail-session.dpapi'


def save_session(client, account):
    import win32crypt
    cookies = []
    for cookie in client.cookies.jar:
        if cookie.is_expired() or cookie.domain.lstrip('.') not in ('mail.mpei.ru', 'mpei.ru'):
            continue
        data = vars(cookie).copy()
        data['rest'] = data.pop('_rest')
        cookies.append(data)
    if not cookies:
        raise ProbeError('No usable cookies to save.')
    raw = json.dumps({'account': account, 'cookies': cookies}, ensure_ascii=False).encode('utf-8')
    encrypted = win32crypt.CryptProtectData(raw, 'MPEI OWA HTTP probe', None, None, None, 1)
    path = session_path()
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix('.tmp')
    temporary.write_bytes(encrypted)
    temporary.replace(path)


def load_session(client):
    import win32crypt
    path = session_path()
    if not path.is_file():
        raise ProbeError('No saved Mail session. Run login first.')
    _, clear = win32crypt.CryptUnprotectData(path.read_bytes(), None, None, None, 1)
    data = json.loads(clear)
    for item in data['cookies']:
        cookie = Cookie(**item)
        if cookie.domain.lstrip('.') in ('mail.mpei.ru', 'mpei.ru') and not cookie.is_expired():
            client.cookies.jar.set_cookie(cookie)
    if not list(client.cookies.jar):
        raise ProbeError('Saved Mail session is expired. Run login explicitly.')
    return data['account']


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('mode', choices=['login', 'refresh', 'clear'])
    parser.add_argument('--show-inbox', action='store_true', help='Print private folder names and inbox metadata locally; do not share.')
    args = parser.parse_args()
    if os.name != 'nt':
        raise ProbeError('The session-saving probe requires Windows DPAPI.')
    if args.mode == 'clear':
        session_path().unlink(missing_ok=True)
        print('Local Mail session removed (not a server logout).')
        return
    if args.mode == 'login' and session_path().exists():
        raise ProbeError('Saved Mail session already exists. Run refresh, or clear before signing in again.')
    with httpx.Client(timeout=httpx.Timeout(25, connect=10), follow_redirects=False,
                      headers={'User-Agent': 'MPEI-Win-Python-Probe/0.1'}) as client:
        owa = Owa(client)
        account = owa.login() if args.mode == 'login' else owa.verify(load_session(client))
        # Save verified auth even if a separate read-only API shape needs debugging.
        save_session(client, account)
        print('SUCCESS: Mail session cookies saved with Windows DPAPI (no password saved).', flush=True)
        folders = owa.folders()
        rows = owa.inbox()
        save_session(client, account)
        print('SUCCESS: verified Mail session, folders and inbox without a browser.', flush=True)
        if args.show_inbox:
            print('Folders:', ', '.join(folders))
            for row in rows:
                senders = row.get('UniqueSenders') or []
                sender = senders[0] if isinstance(senders, list) and senders else ''
                print(f"{row.get('LastDeliveryTime', '')} | {sender} | {row.get('ConversationTopic', '')}")


if __name__ == '__main__':
    try:
        main()
    except ProbeError as error:
        print('STOP:', error, file=sys.stderr)
        sys.exit(1)
    except (KeyboardInterrupt, EOFError):
        print('Cancelled.', file=sys.stderr)
        sys.exit(1)
    except httpx.RequestError as error:
        print(f'STOP: transport error ({type(error).__name__}); no automatic retry.', file=sys.stderr)
        sys.exit(1)
    except Exception as error:
        print(f'STOP: {type(error).__name__}; details omitted for privacy.', file=sys.stderr)
        sys.exit(1)
