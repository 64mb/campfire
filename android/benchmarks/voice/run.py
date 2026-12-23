"""Exercise Android lifecycle and two-way WebRTC on a disposable Rust server."""

import argparse
import ipaddress
import json
from pathlib import Path
import select
import subprocess
import sys
from urllib.parse import urlsplit

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
sys.path.insert(0, str(ROOT / 'desktop'))
from smoke import voice_fixture


def adb(*args, **kwargs):
    return subprocess.run(['adb', *args], check=True, text=True, **kwargs)


def save_exit_info(out, test):
    try:
        result = adb('shell', 'dumpsys', 'activity', 'exit-info', 'chat.campfire.integration',
                     capture_output=True, timeout=10)
        (out / f'{test}-exit-info.txt').write_text(result.stdout)
    except (OSError, UnicodeError, subprocess.SubprocessError):
        print('Could not save Android exit history', file=sys.stderr)


def save_native_exits(out, test):
    try:
        result = adb('shell', 'am', 'instrument', '-w', '-e', 'class', 'chat.campfire.VoiceExitHistoryTest',
                     'chat.campfire.integration.test/androidx.test.runner.AndroidJUnitRunner',
                     capture_output=True, timeout=15)
        lines = [line for line in result.stdout.splitlines() if line.startswith(('native-exit ', 'no native exits '))]
        if lines:
            (out / f'{test}-native-exits.txt').write_text('\n'.join(lines) + '\n')
    except (OSError, UnicodeError, subprocess.SubprocessError):
        print('Could not read native exit phases', file=sys.stderr)


def instrument(env, test, out, **options):
    args = ['shell', 'am', 'instrument', '-w']
    fields = {'class': 'chat.campfire.' + test, 'voiceServer': env['CAMPFIRE_FIXTURE_ORIGIN'],
              'voiceEmail': env['CAMPFIRE_FIXTURE_FIRST_EMAIL'], 'voicePassword': env['CAMPFIRE_FIXTURE_PASSWORD'], **options}
    for key, value in fields.items():
        args.extend(['-e', key, str(value)])
    args.append('chat.campfire.integration.test/androidx.test.runner.AndroidJUnitRunner')
    crashed = False
    try:
        result = adb(*args, capture_output=True, timeout=300)
    except subprocess.TimeoutExpired:
        failure = 'timed out'
    except subprocess.CalledProcessError as error:
        failure = f'failed with adb exit code {error.returncode}'
    except (OSError, UnicodeError):
        failure = 'failed to run adb'
    else:
        print(result.stdout.replace(fields['voicePassword'], '[redacted]').replace(fields['voiceEmail'], '[redacted]'),
              flush=True)
        if 'OK (1 test)' in result.stdout:
            return
        failure = 'failed'
        crashed = 'Process crashed' in result.stdout

    save_exit_info(out, test)
    # a new instrumentation run would stop a test that is still running after an adb timeout
    if crashed:
        save_native_exits(out, test)
    raise SystemExit(f'Android instrumentation {test} {failure}')


def measure(env, out, max_median_ms):
    clock = out / 'clock.json'
    with clock.open('w') as stream:
        subprocess.run([sys.executable, HERE / 'clock.py'], stdout=stream, check=True)
    android = out / 'android.log'
    browser = out / 'browser.json'
    with android.open('w') as stream, subprocess.Popen(
        ['adb', 'logcat', '-T', '1', '-v', 'brief', '-s', 'CampfireVoiceStats:I', 'CampfireVoiceTone:I'], stdout=stream
    ) as logger:
        try:
            with subprocess.Popen(['node', HERE / 'browser-call.mjs', browser], env=env,
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as page:
                try:
                    if not select.select([page.stdout], [], [], 60)[0] or page.stdout.readline().strip() != 'connected':
                        raise SystemExit('Browser call failed or timed out')
                    instrument(env, 'VoiceLatencyIntegrationTest', out, voiceMeasureRoomId=env['CAMPFIRE_FIXTURE_ROOM'],
                               voiceMeasureSeconds=22, voiceMeasureTones='true')
                finally:
                    page.stdin.close()
                    try:
                        page.wait(timeout=30)
                    except subprocess.TimeoutExpired:
                        page.kill()
                        page.wait()
                        raise
                if page.returncode:
                    raise SystemExit('Browser capture failed')
        finally:
            logger.terminate()
    summary = subprocess.check_output([sys.executable, HERE / 'summarize.py', clock, browser, android], text=True)
    (out / 'summary.json').write_text(summary)
    print(summary)
    report = json.loads(summary)
    if any(report['selfToneDetections'].values()):
        raise SystemExit('Own test tone returned on a remote audio track')
    for name in ['webToAndroid', 'androidToWeb']:
        route = report[name]
        if route['matched'] < 10 or route['matched'] < 0.9 * route['sent']:
            raise SystemExit(f'{name}: insufficient matching pulses')
        if not 0 <= route['medianMs'] <= max_median_ms:
            raise SystemExit(f'{name}: check clock sync or latency, median outside 0..{max_median_ms} ms')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('address', type=ipaddress.IPv4Address, help='LAN IPv4 of the host reachable from the phone')
    parser.add_argument('output', type=Path)
    parser.add_argument('--cycles', type=int, default=2, choices=range(2, 21))
    parser.add_argument('--lifecycle-only', action='store_true')
    parser.add_argument('--max-median-ms', type=int, default=250)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=False)
    with voice_fixture(str(args.address), solid=not args.lifecycle_only) as env:
        port = 'tcp:' + str(urlsplit(env['CAMPFIRE_FIXTURE_ORIGIN']).port)
        adb('reverse', '--no-rebind', port, port)
        try:
            instrument(env, 'VoiceCallIntegrationTest', args.output, voiceCycles=args.cycles)
            if not args.lifecycle_only:
                measure(env, args.output, args.max_median_ms)
        finally:
            adb('reverse', '--remove', port)


if __name__ == '__main__':
    main()
