import base64
import json
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch
from urllib.parse import parse_qs

import httpx
import mail_probe as m

LOGIN = '''<form method="POST" action="/CookieAuth.dll?Logon"><input type="text" name="username"><input type="password" name="password"><input type="hidden" name="destination" value="/owa/"><input type="checkbox" name="flag" checked value="1"></form>'''


def mailbox(identity='fixture@example.invalid'):
    return {'owaUserConfig': {'SessionSettings': {'UserPrincipalName': identity}}}


def service(body):
    return {'Body': {'ResponseCode': 'NoError', 'ResponseClass': 'Success', **body}}


class MailProbeTests(unittest.TestCase):
    def test_login_read_and_restore(self):
        calls = []
        def handler(req):
            calls.append((req.method, req.url.path))
            path = req.url.path.lower()
            if path == '/owa/':
                if 'auth=invented' in req.headers.get('Cookie', ''):
                    return httpx.Response(200, headers={'Set-Cookie':'X-OWA-CANARY=fixture-token; Path=/owa/; Secure; HttpOnly'}, text='mailbox')
                return httpx.Response(302, headers={'Location':'/CookieAuth.dll?GetLogon'})
            if path == '/cookieauth.dll' and req.method == 'GET':
                return httpx.Response(200, text=LOGIN)
            if path == '/cookieauth.dll' and req.method == 'POST':
                self.assertEqual(parse_qs(req.content.decode()), {'destination':['/owa/'], 'flag':['1'], 'username':['fixture'], 'password':['fixture-password']})
                return httpx.Response(302, headers={'Location':'/owa/', 'Set-Cookie':'auth=invented; Path=/; Secure; HttpOnly'})
            self.assertIn('auth=invented', req.headers.get('Cookie', ''))
            if path == '/owa/sessiondata.ashx':
                self.assertEqual(req.content, b'')
                return httpx.Response(200, json=mailbox())
            self.assertEqual(path, '/owa/service.svc')
            self.assertEqual(req.headers['X-OWA-CANARY'], 'fixture-token')
            payload = json.loads(req.content)
            action = req.url.params['action']
            self.assertEqual(payload['Header']['RequestServerVersion'], 'Exchange2013')
            if action == 'FindFolder':
                self.assertEqual(payload['Body']['ParentFolderIds'][0]['Id'], 'msgfolderroot')
                return httpx.Response(200, json=service({'ResponseMessages': {'Items': [{'ResponseCode':'NoError', 'RootFolder':{'Folders':[{'FolderId':{'Id':'fixture-folder'}, 'DisplayName':'Inbox'}], 'IncludesLastItemInRange':True}}]}}))
            self.assertEqual(action, 'FindConversation')
            self.assertEqual(payload['Body']['ParentFolderId']['BaseFolderId']['Id'], 'inbox')
            return httpx.Response(200, json=service({'Conversations':[{'ConversationId':{'Id':'fixture-thread'}, 'ConversationTopic':'Synthetic', 'UnreadCount':1}], 'TotalConversationsInView':1}))
        fake = SimpleNamespace(CryptProtectData=lambda data,*args:b'fixture:'+data,
                               CryptUnprotectData=lambda data,*args:('',data.removeprefix(b'fixture:')))
        with tempfile.TemporaryDirectory() as tmp:
            with patch.dict(sys.modules, {'win32crypt': fake}), patch.object(m,'session_path',return_value=Path(tmp)/'mail.dpapi'):
                with httpx.Client(transport=httpx.MockTransport(handler)) as client:
                    owa = m.Owa(client)
                    with patch('getpass.getpass', side_effect=['fixture','fixture-password']):
                        account = owa.login()
                    self.assertEqual(owa.folders(), ['Inbox'])
                    self.assertEqual(owa.inbox()[0]['ConversationTopic'],'Synthetic')
                    m.save_session(client,account)
                with httpx.Client(transport=httpx.MockTransport(handler)) as client:
                    self.assertEqual(m.Owa(client).verify(m.load_session(client)),account)
                    self.assertEqual(m.Owa(client).folders(),['Inbox'])
                    self.assertEqual(len(m.Owa(client).inbox()),1)
                    self.assertNotIn('Cookie',client.build_request('GET','https://example.com').headers)
        self.assertEqual(calls.count(('POST','/CookieAuth.dll')),1)

    def test_basic_challenge_uses_credentials_only_after_challenge(self):
        calls = []
        def handler(req):
            calls.append(req)
            if len(calls) == 1:
                self.assertNotIn('Authorization', req.headers)
                return httpx.Response(401, headers={'WWW-Authenticate': 'Basic realm="fixture"'})
            self.assertEqual(req.headers.get('Authorization'), 'Basic '+base64.b64encode(b'fixture:fixture-password').decode())
            if req.url.path == '/owa/':
                return httpx.Response(200, headers={'Set-Cookie':'X-OWA-CANARY=fixture-token; Path=/owa/; Secure; HttpOnly'})
            if req.url.path == '/owa/sessiondata.ashx':
                return httpx.Response(200, json=mailbox())
            self.assertEqual(req.url.path, '/owa/service.svc')
            self.assertEqual(req.headers.get('X-OWA-CANARY'),'fixture-token')
            return httpx.Response(200, json=service({'Conversations':[]}))
        with httpx.Client(transport=httpx.MockTransport(handler)) as client:
            owa = m.Owa(client)
            with patch('getpass.getpass', side_effect=['fixture','fixture-password']):
                self.assertTrue(owa.login())
            self.assertEqual(owa.inbox(), [])
            with self.assertRaises(m.ProbeError):
                owa.request('test','https://example.com/')
        self.assertEqual(len(calls), 4)

    def test_basic_rejected_not_retried(self):
        calls = []
        def handler(req):
            calls.append(req)
            return httpx.Response(401, headers={'WWW-Authenticate':'Basic realm="fixture"'})
        with httpx.Client(transport=httpx.MockTransport(handler)) as client:
            with patch('getpass.getpass', side_effect=['fixture','invalid-password']):
                with self.assertRaisesRegex(m.ProbeError,'401'):
                    m.Owa(client).login()
        self.assertEqual(len(calls),2)

    def test_unknown_challenge_not_attempted(self):
        with httpx.Client(transport=httpx.MockTransport(lambda req: httpx.Response(401,headers={'WWW-Authenticate':'Negotiate'}))) as client:
            with patch('getpass.getpass', side_effect=AssertionError('No prompt allowed')):
                with self.assertRaisesRegex(m.ProbeError,'401'):
                    m.Owa(client).login()

    def test_denial_stops_without_credentials(self):
        with httpx.Client(transport=httpx.MockTransport(lambda req: httpx.Response(403))) as client:
            with patch('getpass.getpass', side_effect=AssertionError('No prompt allowed')):
                with self.assertRaisesRegex(m.ProbeError,'403'):
                    m.Owa(client).login()

    def test_reject_cross_origin_and_replay(self):
        for status, location in [(302,'https://example.com/'),(307,m.ROOT)]:
            calls=[]
            def handler(req):
                calls.append(req)
                return httpx.Response(status,headers={'Location':location})
            with httpx.Client(transport=httpx.MockTransport(handler)) as client:
                with self.assertRaises(m.ProbeError):
                    m.Owa(client).request('test',m.ROOT,'POST',allow_redirect=True)
            self.assertEqual(len(calls),1)

    def test_different_mailbox_refused(self):
        with httpx.Client(transport=httpx.MockTransport(lambda req:httpx.Response(200,json=mailbox()))) as client:
            with self.assertRaisesRegex(m.ProbeError,'different mailbox'):
                m.Owa(client).verify('wrong-account')

    def test_untrusted_login_action_refused(self):
        reply=m.Reply(m.ROOT,200,LOGIN.replace('/CookieAuth.dll?Logon','https://example.com/').encode())
        with self.assertRaises(m.ProbeError):
            m.login_form(reply)

    def test_mutation_not_allowed(self):
        with httpx.Client(transport=httpx.MockTransport(lambda req:self.fail('Unexpected network request'))) as client:
            with self.assertRaisesRegex(m.ProbeError,'read-only'):
                m.Owa(client).service('CreateItem',{})


if __name__ == '__main__':
    unittest.main()
