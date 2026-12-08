"""One-account BARS HTTP probe. Run only with your own authorized account."""
import argparse
import getpass
import json
import os
import re
import sys
import time
from dataclasses import dataclass
from http.cookiejar import Cookie
from pathlib import Path
from urllib.parse import parse_qsl, urlencode, urljoin, urlsplit

import httpx
from lxml import html

ORIGIN = 'https://bars.mpei.ru'
ROOT = '/bars_web/'
MENU = ROOT + 'Auth/Menu'
LIST = ROOT + 'ST/Student/ListStudent'
STUDENT = ROOT + 'ST/Student/Main'
MAIN = ROOT + 'ST_Study/Main/Main'
SUMMARY = ROOT + 'ST_Study/Main/Summary'
LANDING = ROOT + 'Account/Landing'
ACCEPT = 'text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8'
MAX_BODY = 2_000_000


class ProbeError(Exception):
    pass


def trusted(url):
    u = urlsplit(url)
    if (u.scheme != 'https' or u.netloc.lower() not in ('bars.mpei.ru', 'bars.mpei.ru:443')
            or u.fragment or '%' in u.path or '\\' in u.path
            or any(part in ('.', '..') for part in u.path.split('/'))
            or not (u.path in (ROOT, LIST, STUDENT, MAIN, SUMMARY, LANDING)
                    or u.path.startswith(ROOT + 'Auth/'))):
        raise ProbeError('Untrusted origin or route; stopped.')
    return url


def student_id(url):
    values = [(k, v) for k, v in parse_qsl(urlsplit(url).query, keep_blank_values=True)
              if k.lower() == 'studentid']
    if not values:
        return None
    if (len(values) != 1 or values[0][0] != 'studentID'
            or not re.fullmatch(r'[A-Za-z0-9-]{1,128}', values[0][1])):
        raise ProbeError('Invalid or ambiguous student identity; stopped.')
    return values[0][1]


def scoped_url(path, student):
    return ORIGIN + path + '?' + urlencode({'studentID': student})


def clean(node):
    return ' '.join(' '.join(node.itertext()).split())


@dataclass
class Page:
    url: str
    body: bytes
    encoding: str | None = None

    @property
    def route(self):
        return urlsplit(self.url).path

    @property
    def doc(self):
        try:
            return html.fromstring(self.body, parser=html.HTMLParser(no_network=True, encoding=self.encoding))
        except (ValueError, html.etree.ParserError):
            raise ProbeError('Expected HTML but received an unreadable page.') from None


def form(page, field):
    matches = page.doc.xpath('//form[.//input[@name=$field]]', field=field)
    if not matches:
        return None
    if len(matches) != 1:
        raise ProbeError('Ambiguous sign-in form.')
    element = matches[0]
    method = (element.get('method') or '').lower()
    if method != 'post':
        raise ProbeError('Expected POST sign-in form; stopped.')
    action = trusted(urljoin(page.url, element.get('action') or page.url))
    hidden = [(e.get('name'), e.get('value', '')) for e in
              element.xpath('.//input[@name and translate(@type,"ABCDEFGHIJKLMNOPQRSTUVWXYZ","abcdefghijklmnopqrstuvwxyz")="hidden"]')]
    return action, hidden


def fields_for(form_data, values):
    hidden = form_data[1]
    names = {k for k, _ in values}
    # ASP.NET expects the checked RememberMe value before the hidden false value.
    return ([(k, v) for k, v in hidden if k not in names] + values
            + [(k, v) for k, v in hidden if k == 'RememberMe' and k in names])


def links(page, routes):
    found = []
    for link in page.doc.xpath('//a[@href]'):
        url = urljoin(page.url, link.get('href'))
        if urlsplit(url).path not in routes:
            continue
        try:
            trusted(url)
        except ProbeError:
            continue
        found.append(url)
    return found


def scoped_ids(page, routes):
    return {i for url in links(page, routes) if (i := student_id(url))}


def require_study(page, route, student):
    if form(page, 'Password') or form(page, 'AF2_Code'):
        raise ProbeError('Session expired or verification required. Use login explicitly.')
    if (page.route != route or student_id(page.url) != student
            or scoped_ids(page, (MAIN, SUMMARY)) - {student}):
        raise ProbeError('Student identity or study route mismatch; stopped.')


def parse_marks(page):
    container = page.doc.xpath('//*[@id="div-Student_SemesterSheet__Mark"]')
    if len(container) != 1:
        raise ProbeError('Marks container missing or ambiguous.')
    result = []
    blocks = container[0].xpath('.//div[starts-with(@id,"s_ss_") and contains(concat(" ",normalize-space(@class)," ")," collapse ")]')
    for block in blocks:
        heading = block.xpath('preceding-sibling::*[1]')
        if not heading or not clean(heading[0]):
            raise ProbeError('Discipline heading missing.')
        rows = []
        for row in block.xpath('.//tr[not(contains(concat(" ",normalize-space(@class)," ")," collapse "))]'):
            cells = [clean(cell) for cell in row.xpath('./td|./th')]
            if any(cells):
                rows.append(cells)
        result.append((clean(heading[0]), rows))
    if not result:
        raise ProbeError('Marks container exists but no discipline blocks were recognized.')
    return result


def parse_summary(page):
    table = page.doc.xpath('//*[@id="tableMarkSummary"]')
    if len(table) != 1:
        raise ProbeError('Weekly grade summary missing or ambiguous.')
    rows = [[clean(cell) for cell in row.xpath('./td|./th')]
            for row in table[0].xpath('.//tr')]
    if not any(any(row) for row in rows[1:]):
        raise ProbeError('Weekly grade summary has no recognized records.')
    return rows


class Bars:
    def __init__(self, client):
        self.client = client

    def request(self, stage, url, method='GET', fields=None, referer=None, student=None, ajax=False):
        for _ in range(7):
            trusted(url)
            if student is not None and student_id(url) not in (None, student):
                raise ProbeError('Redirect attempted to change student identity.')
            headers = {'Accept': 'application/json, */*;q=0.8' if ajax else ACCEPT}
            if referer:
                headers['Referer'] = trusted(referer)
            content = None
            if method == 'POST':
                headers.update({'Origin': ORIGIN, 'Content-Type': 'application/x-www-form-urlencoded'})
                content = urlencode(fields).encode('ascii')
            if ajax:
                headers['X-Requested-With'] = 'XMLHttpRequest'
            start = time.monotonic()
            with self.client.stream(method, url, headers=headers, content=content) as response:
                status = response.status_code
                # Only stage, numeric status, protocol and elapsed time. No URLs, cookies or credentials.
                print(f'[{stage}] {method} {response.http_version} {status} ({time.monotonic()-start:.2f}s)', flush=True)
                if status in (401, 403, 429):
                    raise ProbeError(f'HTTP {status}: access refused/rate limited; no fallback or retry.')
                if status in (301, 302, 303, 307, 308):
                    if method == 'POST' and status in (307, 308):
                        raise ProbeError('Refused to replay credentials or verification code.')
                    if not response.headers.get('location'):
                        raise ProbeError('Redirect missing Location.')
                    url = trusted(urljoin(url, response.headers['location']))
                    method, fields = 'GET', None
                    continue
                if not 200 <= status < 300:
                    raise ProbeError(f'HTTP {status}; stopped.')
                body = bytearray()
                for chunk in response.iter_bytes():
                    body.extend(chunk)
                    if len(body) > MAX_BODY:
                        raise ProbeError('Response too large; stopped.')
                return Page(url, bytes(body), response.charset_encoding)
        raise ProbeError('Too many redirects.')

    def post(self, stage, page, form_data, values):
        return self.request(stage, form_data[0], 'POST', fields_for(form_data, values), page.url)

    def login(self):
        page = self.request('login page', ORIGIN + MENU)
        login = form(page, 'Password')
        if not login:
            raise ProbeError('No recognized login form. No credentials were requested.')
        account = input('MPEI account: ').strip()
        password = getpass.getpass('Password: ')
        if not account or not password:
            raise ProbeError('Empty credentials; stopped.')
        page = self.post('credentials', page, login,
                         [('Account', account), ('Password', password), ('RememberMe', 'true')])
        del password
        challenge = form(page, 'AF2_Code')
        after_code = challenge is not None
        if challenge:
            print('MAX verification required.')
            if input('Request one MAX code? [y/N]: ').strip().lower() != 'y':
                raise ProbeError('Cancelled; no code requested.')
            reply = self.request('MAX delivery', ORIGIN + ROOT + 'Auth/JSON_SendAF2_Code?' +
                                 urlencode({'tid': 3, '_': int(time.time()*1000)}),
                                 referer=page.url, ajax=True)
            try:
                delivered = json.loads(reply.body)
            except (ValueError, UnicodeError):
                raise ProbeError('MAX delivery did not return valid JSON.') from None
            if not isinstance(delivered, dict) or delivered.get('success') is not True:
                raise ProbeError('MAX code delivery was not confirmed.')
            code = getpass.getpass('MAX code: ').strip()
            if not re.fullmatch(r'[0-9]{6}', code):
                raise ProbeError('Expected six digits; no code submitted.')
            page = self.post('code confirmation', page, challenge, [('AF2_Code', code)])
            del code
        if form(page, 'Password') or form(page, 'AF2_Code'):
            raise ProbeError('Sign-in not accepted; no automatic retry.')
        expected = None
        if page.route == MENU:
            if not links(page, (LIST,)):
                raise ProbeError('No own-student list in the authenticated menu.')
            listing = self.request('student list', ORIGIN + LIST, referer=page.url)
            if listing.route != LIST:
                raise ProbeError('Unexpected student-list route.')
            ids = scoped_ids(listing, (STUDENT,))
            if len(ids) != 1:
                raise ProbeError('Own-student selection is ambiguous; stopped.')
            expected = next(iter(ids))
            page = self.request('own student', scoped_url(STUDENT, expected), referer=listing.url, student=expected)
        elif after_code and (page.route == LANDING or page.route.startswith(ROOT + 'Auth/')):
            page = self.request('own study page', ORIGIN + MAIN, referer=page.url)
        if page.route != MAIN:
            raise ProbeError('Unexpected authenticated route; stopped.')
        ids = scoped_ids(page, (MAIN, SUMMARY))
        if current := student_id(page.url):
            ids.add(current)
        if len(ids) != 1 or (expected and ids != {expected}):
            raise ProbeError('Own-student identity cannot be verified.')
        student = next(iter(ids))
        if student_id(page.url) is None:
            page = self.request('verified study page', scoped_url(MAIN, student), referer=page.url, student=student)
        return self.extract(page, student)

    def refresh(self, student):
        return self.extract(self.request('saved session', scoped_url(MAIN, student), student=student), student)

    def extract(self, page, student):
        require_study(page, MAIN, student)
        marks = parse_marks(page)
        print(f'[main] recognized {len(marks)} discipline(s).', flush=True)
        weekly = self.request('weekly grades', scoped_url(SUMMARY, student), referer=page.url, student=student)
        require_study(weekly, SUMMARY, student)
        summary = parse_summary(weekly)
        if not any(c.name == 'ses_bars' and c.value and not c.is_expired() for c in self.client.cookies.jar):
            raise ProbeError('No valid ses_bars cookie after academic retrieval.')
        return student, marks, summary


def session_path():
    return Path(os.environ['LOCALAPPDATA']) / 'MPEI-Win-Probe' / 'bars-session.dpapi'


def save_session(client, student):
    import win32crypt
    cookies = []
    for c in client.cookies.jar:
        if c.is_expired() or c.domain.lstrip('.') not in ('bars.mpei.ru', 'mpei.ru'):
            continue
        item = vars(c).copy()
        item['rest'] = item.pop('_rest')
        cookies.append(item)
    data = json.dumps({'student': student, 'cookies': cookies}, ensure_ascii=False).encode('utf-8')
    # Current-user DPAPI encryption; no password or grade data stored.
    encrypted = win32crypt.CryptProtectData(data, 'MPEI BARS HTTP probe', None, None, None, 1)
    path = session_path()
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix('.tmp')
    temporary.write_bytes(encrypted)
    temporary.replace(path)


def load_session(client):
    import win32crypt
    path = session_path()
    if not path.is_file():
        raise ProbeError('No saved session. Run login first.')
    _, clear = win32crypt.CryptUnprotectData(path.read_bytes(), None, None, None, 1)
    data = json.loads(clear)
    student = data['student']
    if not re.fullmatch(r'[A-Za-z0-9-]{1,128}', student):
        raise ProbeError('Invalid saved student identity.')
    for item in data['cookies']:
        cookie = Cookie(**item)
        if cookie.domain.lstrip('.') in ('bars.mpei.ru', 'mpei.ru') and not cookie.is_expired():
            client.cookies.jar.set_cookie(cookie)
    if not any(c.name == 'ses_bars' and c.value for c in client.cookies.jar):
        raise ProbeError('Saved BARS session is expired. Run login explicitly.')
    return student


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('mode', choices=['login', 'refresh', 'clear'])
    parser.add_argument('--show-grades', action='store_true', help='Print private grade rows locally; do not share them.')
    args = parser.parse_args()
    if os.name != 'nt':
        raise ProbeError('This session-saving probe is for Windows (DPAPI).')
    if args.mode == 'clear':
        session_path().unlink(missing_ok=True)
        print('Local saved session removed (not a server logout).')
        return
    if args.mode == 'login' and session_path().exists():
        raise ProbeError('A saved session exists. Run refresh, or clear before signing into an account.')
    with httpx.Client(timeout=httpx.Timeout(25, connect=10), follow_redirects=False,
                      headers={'User-Agent': 'MPEI-Win-Python-Probe/0.1'}) as client:
        bars = Bars(client)
        result = bars.login() if args.mode == 'login' else bars.refresh(load_session(client))
        student, marks, summary = result
        print(f'SUCCESS: verified HTTP academic pages; {len(marks)} disciplines, {len(summary)} summary rows.')
        save_session(client, student)
        print('SUCCESS: session saved with Windows DPAPI. Run refresh to verify session reuse.')
        if args.show_grades:
            for heading, rows in marks:
                print('\n' + heading)
                for row in rows:
                    print('  ' + ' | '.join(row))
            print('\nWeekly grade summary:')
            for row in summary:
                print(' | '.join(row))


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
