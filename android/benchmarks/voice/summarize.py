"""Summarize synthetic tone timing and interval deltas from a Campfire voice run."""

import argparse
import json
import re
import statistics
from collections import defaultdict
from pathlib import Path


LOG_ROW = re.compile(r"CampfireVoice(Stats|Tone)\(([^)]*)\):\s+(.*)")


def android_run(log):
    parsed = [match.groups() for match in LOG_ROW.finditer(log)]
    for index in reversed(range(len(parsed))):
        kind, pid, body = parsed[index]
        if kind == "Stats" and body.startswith("sampling-start"):
            break
    else:
        raise SystemExit("No Android WebRTC run found")

    rows = []
    tones = []
    for kind, source, body in parsed[index + 1:]:
        if source != pid:
            continue
        if kind == "Stats" and body == "sampling-finished":
            break
        if body.startswith("{"):
            try:
                (rows if kind == "Stats" else tones).append(json.loads(body))
            except json.JSONDecodeError:
                raise SystemExit("Malformed Android WebRTC sample") from None
    else:
        raise SystemExit("Incomplete Android WebRTC run: missing sampling-finished")
    if not rows:
        raise SystemExit("No Android WebRTC stats in latest run")
    return rows, tones


def markers(tones, direction, android_offset=0):
    return sorted(tone["epochMs"] - android_offset for tone in tones if tone["direction"] == direction)


def pulse_delays(sent, received, start, end):
    attempts = [emission for emission in sent if start <= emission <= end - 650]
    delays = []
    for emission in attempts:
        candidates = [stamp - emission for stamp in received if emission - 30 <= stamp < emission + 650]
        if candidates:
            delays.append(min(candidates))
    return {
        "sent": len(attempts),
        "matched": len(delays),
        "unmatched": len(attempts) - len(delays),
        "medianMs": round(statistics.median(delays), 1) if delays else None,
        "minMs": round(min(delays), 1) if delays else None,
        "maxMs": round(max(delays), 1) if delays else None,
        "valuesMs": [round(delay, 1) for delay in sorted(delays)],
    }


def interval_stats(rows, timestamp, start, end):
    streams = defaultdict(list)
    for row in rows:
        if start <= timestamp(row) <= end:
            streams[(row["type"], row["id"])].append(row)
    result = []
    for (kind, _), stream in streams.items():
        stream.sort(key=timestamp)
        first, last = stream[0], stream[-1]

        def delta(name):
            if name in first and name in last:
                return last[name] - first[name]
            return None

        def mean_delay(name, count):
            duration = delta(name)
            return round(1000 * duration / count, 2) if count and duration is not None else None

        if kind == "inbound-rtp" and (delta("packetsReceived") or 0) > 0:
            samples = delta("jitterBufferEmittedCount")
            result.append({
                "type": kind,
                "received": delta("packetsReceived"),
                "lost": delta("packetsLost"),
                "concealed": delta("concealedSamples"),
                "jitterMs": round(1000 * last["jitter"], 2) if "jitter" in last else None,
                "jitterBufferMs": mean_delay("jitterBufferDelay", samples),
                "jitterTargetMs": mean_delay("jitterBufferTargetDelay", samples),
            })
        if kind == "media-playout" and (delta("totalSamplesCount") or 0) > 0:
            result.append({
                "type": kind,
                "playoutMs": mean_delay("totalPlayoutDelay", delta("totalSamplesCount")),
            })
        if kind == "candidate-pair" and last.get("nominated", True):
            rtt = [row["currentRoundTripTime"] for row in stream if "currentRoundTripTime" in row]
            if rtt:
                result.append({"type": kind, "rttMs": round(1000 * statistics.median(rtt), 2)})
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("clock", type=Path)
    parser.add_argument("browser", type=Path)
    parser.add_argument("android", type=Path)
    args = parser.parse_args()
    clock = json.loads(args.clock.read_text())
    offset = statistics.median(row["androidMinusMacMs"] for row in clock)
    browser = json.loads(args.browser.read_text())
    android, android_tones = android_run(args.android.read_text())

    def android_timestamp(row):
        return row["wallTimeMs"] - offset

    def browser_timestamp(row):
        return row["epochMs"]

    start = min(map(android_timestamp, android)) + 2000
    end = max(map(android_timestamp, android))
    if end <= start:
        raise SystemExit("Android WebRTC run does not extend beyond the two-second warm-up")
    web_tx = markers(browser["tones"], "tx")
    web_rx = markers(browser["tones"], "rx")
    phone_tx = markers(android_tones, "tx", offset)
    phone_rx = markers(android_tones, "rx", offset)
    report = {
        "windowSeconds": round((end - start) / 1000, 1),
        "androidMinusMacMs": round(offset, 1),
        "webToAndroid": pulse_delays(web_tx, phone_rx, start, end),
        "androidToWeb": pulse_delays(phone_tx, web_rx, start, end),
        "selfToneDetections": {
            "android": len(markers(android_tones, "self")),
            "browser": len(markers(browser["tones"], "self")),
        },
        "androidStats": interval_stats(android, android_timestamp, start, end),
        "browserStats": interval_stats(browser["rows"], browser_timestamp, start, end),
        "browserAudioBaseMs": 1000 * (browser.get("baseLatency") or 0),
        "browserAudioOutputMs": 1000 * (browser.get("outputLatency") or 0),
    }
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
