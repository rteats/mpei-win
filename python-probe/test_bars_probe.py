import unittest
import sys
import tempfile
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch
from http.cookiejar import Cookie

import httpx
import bars_probe as b


LOGIN = b'<form method="post" action="Login"><input name="Password"><input type="hidden" name="RememberMe" value="false"><input type="hidden" name="__RequestVerificationToken" value="invented-token"></form>'
CODE = b'<form method="post" action="LoginCode"><input name="AF2_Code"><input type="hidden" name="__RequestVerificationToken" value="invented-code-token"></form>'
MAIN = '<div id="div-Student_SemesterSheet__Mark"><h3>Алгебра</h3><div class="collapse" id="s_ss_1"><table><tr><td>Экзамен</td><td>5</td></tr></table></div></div><a href="/bars_web/ST_Study/Main/Summary?studentID=fixture">summary</a>'
SUMMARY = '<table id="tableMarkSummary"><tr><th>Week</th></tr><tr><td>5</td></tr></table>'


class ProbeTests(unittest.TestCase):
    def test_login_and_refresh(self):
        calls = []
        def handler(req):
            route = req.url.path
            calls.append(route)
            if route == b.MENU:
                return httpx.Response(200, content=LOGIN)
            if route.endswith('/Login'):
                self.assertIn(b'RememberMe=true&RememberMe=false', req.content)
                self.assertIn(b'__RequestVerificationToken=invented-token', req.content)
                return httpx.Response(200, content=CODE)
            if route.endswith('/JSON_SendAF2_Code'):
                self.assertEqual(req.url.params['tid'], '3')
                return httpx.Response(200, json={'success': True})
            if route.endswith('/LoginCode'):
                self.assertIn(b'AF2_Code=12345678', req.content)
                return httpx.Response(302, headers={'Location': b.MAIN+'?studentID=fixture',
                    'Set-Cookie': 'ses_bars=invented; Path=/bars_web/; Secure; HttpOnly'})
            self.assertIn('ses_bars=invented', req.headers.get('Cookie', ''))
            self.assertEqual(req.url.params['studentID'], 'fixture')
            return httpx.Response(200, text=MAIN if route == b.MAIN else SUMMARY,
                                  headers={'Content-Type':'text/html; charset=utf-8'})
        with httpx.Client(transport=httpx.MockTransport(handler)) as client:
            with patch('builtins.input', side_effect=['fixture-user', 'y']), patch('getpass.getpass', side_effect=['fixture-password','12345678']):
                student, marks, summary = b.Bars(client).login()
            self.assertEqual(student, 'fixture')
            self.assertEqual(marks, [('Алгебра', [['Экзамен','5']])])
            self.assertEqual(summary[-1], ['5'])
            self.assertEqual(b.Bars(client).refresh(student), (student, marks, summary))
            # Preserve host-only, path, session-only, and HttpOnly cookie fields.
            for cookie in client.cookies.jar:
                item = vars(cookie).copy()
                item['rest'] = item.pop('_rest')
                self.assertEqual(vars(Cookie(**item)), vars(cookie))
        self.assertEqual(sum(r.endswith('/JSON_SendAF2_Code') for r in calls), 1)

    def test_session_roundtrip_in_fresh_client(self):
        # Fake the Windows-only DPAPI API to exercise serialization and restore;
        # this test is not a test of encryption itself.
        fake = SimpleNamespace(CryptProtectData=lambda data, *args: b'fixture:' + data,
                               CryptUnprotectData=lambda data, *args: ('', data.removeprefix(b'fixture:')))
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'session.dpapi'
            with patch.dict(sys.modules, {'win32crypt': fake}), patch.object(b, 'session_path', return_value=path):
                with httpx.Client(transport=httpx.MockTransport(lambda req: httpx.Response(200, headers={'Set-Cookie':'ses_bars=invented; Path=/bars_web/; Secure; HttpOnly'}))) as source:
                    source.get(b.ORIGIN+b.MENU)
                    b.save_session(source, 'fixture')
                with httpx.Client(transport=httpx.MockTransport(lambda req: httpx.Response(200))) as restored:
                    self.assertEqual(b.load_session(restored), 'fixture')
                    request = restored.build_request('GET', b.scoped_url(b.MAIN,'fixture'))
                    self.assertIn('ses_bars=invented', request.headers.get('Cookie',''))
                    outside = restored.build_request('GET', 'https://example.com/')
                    self.assertNotIn('Cookie', outside.headers)

    def test_denial_stops_before_credentials(self):
        calls = []
        def handler(req):
            calls.append(req)
            return httpx.Response(403)
        with httpx.Client(transport=httpx.MockTransport(handler)) as client:
            with patch('builtins.input', side_effect=AssertionError('Must not ask credentials')):
                with self.assertRaisesRegex(b.ProbeError, '403'):
                    b.Bars(client).login()
        self.assertEqual(len(calls), 1)

    def test_untrusted_redirect_and_post_replay_are_rejected(self):
        for status, location in [(302, 'https://example.com/'), (307,b.ORIGIN+b.MENU)]:
            calls=[]
            def handler(req):
                calls.append(req)
                return httpx.Response(status, headers={'Location':location})
            with httpx.Client(transport=httpx.MockTransport(handler)) as client:
                with self.assertRaises(b.ProbeError):
                    b.Bars(client).request('test', b.ORIGIN+b.MENU, 'POST', [('Password','invented')])
            self.assertEqual(len(calls), 1)

    def test_student_mismatch_is_rejected(self):
        page=b.Page(b.ORIGIN+b.MAIN+'?studentID=fixture', MAIN.replace('studentID=fixture','studentID=other').encode())
        with self.assertRaisesRegex(b.ProbeError, 'mismatch'):
            b.require_study(page,b.MAIN,'fixture')


if __name__ == '__main__':
    unittest.main()
