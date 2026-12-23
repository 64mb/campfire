import io
import subprocess
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest.mock import patch

import run
from summarize import android_run


START = 'I/CampfireVoiceStats( 42): sampling-start mode=baseline\n'
FINISH = 'I/CampfireVoiceStats( 42): sampling-finished\n'
STATS = 'I/CampfireVoiceStats( 42): {"wallTimeMs":1000}\n'
TONE = 'I/CampfireVoiceTone( 42): {"direction":"tx","epochMs":1000}\n'


class AndroidRunTest(unittest.TestCase):
    def test_only_latest_window_for_reused_pid(self):
        sample = START + STATS + TONE + FINISH
        other_pid = (STATS + TONE + FINISH).replace(' 42', ' 43')
        log = sample + START + other_pid + STATS + TONE + FINISH + TONE
        self.assertEqual(android_run(log), ([{'wallTimeMs': 1000}], [{'direction': 'tx', 'epochMs': 1000}]))

    def test_invalid_latest_run_never_falls_back(self):
        for suffix, reason in [(TONE + FINISH, 'No Android WebRTC stats'),
                               (STATS + FINISH.replace('42', '43'), 'missing sampling-finished'),
                               (STATS.replace('}', '') + FINISH, 'Malformed')]:
            with self.subTest(reason=reason), self.assertRaisesRegex(SystemExit, reason):
                android_run(START + STATS + FINISH + START + suffix)


class InstrumentTest(unittest.TestCase):
    env = {'CAMPFIRE_FIXTURE_ORIGIN': 'http://localhost', 'CAMPFIRE_FIXTURE_FIRST_EMAIL': 'fixture@example.com',
           'CAMPFIRE_FIXTURE_PASSWORD': 'secret-value'}

    def test_failure_retains_scoped_history_without_printing_credentials(self):
        for result, reason in [(subprocess.CompletedProcess([], 0, 'failed secret-value fixture@example.com'), 'failed'),
                               (subprocess.CalledProcessError(7, ['secret-value']), 'exit code 7'),
                               (subprocess.TimeoutExpired(['secret-value'], 300), 'timed out')]:
            with self.subTest(reason=reason), tempfile.TemporaryDirectory() as directory:
                output = io.StringIO()
                history = subprocess.CompletedProcess([], 0, 'history')
                with patch.object(run, 'adb', side_effect=[result, history]) as adb, redirect_stdout(output):
                    with self.assertRaisesRegex(SystemExit, reason) as failure:
                        run.instrument(self.env, 'VoiceTest', Path(directory))
                adb.assert_called_with('shell', 'dumpsys', 'activity', 'exit-info', 'chat.campfire.integration',
                                       capture_output=True, timeout=10)
                self.assertEqual((Path(directory) / 'VoiceTest-exit-info.txt').read_text(), 'history')
                for secret in ['secret-value', 'fixture@example.com']:
                    self.assertNotIn(secret, output.getvalue() + str(failure.exception))
                self.assertIsNone(failure.exception.__context__)

    def test_history_timeout_preserves_original_failure(self):
        errors = [subprocess.CalledProcessError(7, []), subprocess.TimeoutExpired([], 10)]
        with patch.object(run, 'adb', side_effect=errors), redirect_stderr(io.StringIO()):
            with self.assertRaisesRegex(SystemExit, 'exit code 7'):
                run.instrument(self.env, 'VoiceTest', Path('.'))

    def test_success_skips_history(self):
        with patch.object(run, 'adb', return_value=subprocess.CompletedProcess([], 0, 'OK (1 test)')) as adb:
            with redirect_stdout(io.StringIO()):
                run.instrument(self.env, 'VoiceTest', Path('.'))
            adb.assert_called_once()

    def test_native_crash_fetches_only_exit_metadata_from_the_target(self):
        crash = subprocess.CompletedProcess([], 0, 'INSTRUMENTATION_RESULT: shortMsg=Process crashed.')
        history = subprocess.CompletedProcess([], 0, 'history')
        record = 'native-exit timestampMs=1000 pid=12 status=6 phase=voice:ice'
        details = subprocess.CompletedProcess([], 0, f'test output\n{record}\nOK (1 test)')
        with tempfile.TemporaryDirectory() as directory:
            with patch.object(run, 'adb', side_effect=[crash, history, details]) as adb, redirect_stdout(io.StringIO()):
                with self.assertRaisesRegex(SystemExit, 'failed'):
                    run.instrument(self.env, 'VoiceTest', Path(directory))
            self.assertIn('chat.campfire.VoiceExitHistoryTest', adb.call_args.args)
            self.assertEqual((Path(directory) / 'VoiceTest-native-exits.txt').read_text(), record + '\n')
