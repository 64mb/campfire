"""Estimate the Android wall-clock offset over an existing ADB connection."""

import json
import subprocess
import time


def main():
    samples = []
    with subprocess.Popen(
        ["adb", "shell", "-T", "while read token; do date +%s%3N; done"],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
    ) as shell:
        for index in range(21):
            before = time.time_ns() / 1e6
            shell.stdin.write("sample\n")
            shell.stdin.flush()
            android = int(shell.stdout.readline())
            after = time.time_ns() / 1e6
            if index:
                samples.append({
                    "rttMs": after - before,
                    "androidMinusMacMs": android - (before + after) / 2,
                })
        shell.stdin.close()
    print(json.dumps(sorted(samples, key=lambda row: row["rttMs"])[:8]))


if __name__ == "__main__":
    main()
