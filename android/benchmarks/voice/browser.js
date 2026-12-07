(() => {
  if (window.campfireLatency) return "already installed";
  const AudioContext = window.AudioContext || window.webkitAudioContext;
  const OriginalPeer = window.RTCPeerConnection;
  const period = 1.2;
  const pulse = 0.14;
  const rows = [];
  const rx = [];
  const streams = [];
  let toneStart;
  let ctx;
  let pc;
  let lastTone = new WeakMap();
  const statsTypes = new Set(["inbound-rtp", "outbound-rtp", "media-playout", "transport", "candidate-pair", "remote-inbound-rtp"]);
  const audioContext = () => ctx ??= new AudioContext({sampleRate: 48000, latencyHint: "interactive", sinkId: {type: "none"}});
  const follow = (event) => {
    if (event.track.kind !== "audio") return;
    const context = audioContext();
    const source = context.createMediaStreamSource(new MediaStream([event.track]));
    const detector = context.createScriptProcessor(256, 1, 1);
    const step = 2 * Math.PI * 700 / context.sampleRate;
    detector.onaudioprocess = (e) => {
      const samples = e.inputBuffer.getChannelData(0);
      let power = 0, amp1 = 0, amp2 = 0;
      for (let i = 0; i < samples.length; i++) {
        const sample = samples[i];
        power += sample * sample;
        amp1 += sample * Math.cos(step * i);
        amp2 += sample * Math.sin(step * i);
      }
      const ratio = 2 * (amp1 * amp1 + amp2 * amp2) / (samples.length * power);
      const detected = power / samples.length > 0.0001 && ratio > 0.55;
      if (detected && !lastTone.get(detector)) rx.push({direction: "rx", epochMs: Date.now()});
      lastTone.set(detector, detected);
    };
    source.connect(detector);
    detector.connect(context.destination);
    streams.push([source, detector]);
  };
  window.RTCPeerConnection = class extends OriginalPeer {
    constructor(...args) {
      super(...args);
      pc = this;
      this.addEventListener("track", follow);
    }
  };
  navigator.mediaDevices.getUserMedia = async () => {
    const context = audioContext();
    await context.resume();
    const destination = context.createMediaStreamDestination();
    const frames = Math.round(period * context.sampleRate);
    const buffer = context.createBuffer(1, frames, context.sampleRate);
    const samples = buffer.getChannelData(0);
    for (let i = 0; i < pulse * context.sampleRate; i++) {
      const time = i / context.sampleRate;
      samples[i] = 0.27 * Math.sin(2 * Math.PI * 900 * time) * Math.min(1, time / 0.002, (pulse - time) / 0.002);
    }
    const source = context.createBufferSource();
    source.buffer = buffer;
    source.loop = true;
    source.connect(destination);
    toneStart = context.currentTime + 0.1;
    source.start(toneStart);
    streams.push([source, destination]);
    return destination.stream;
  };
  setInterval(async () => {
    if (pc?.connectionState !== "connected") return;
    try {
      const data = await pc.getStats();
      const epochMs = Date.now();
      data.forEach((s) => {
        if (statsTypes.has(s.type) && (!s.kind || s.kind === "audio")) rows.push({epochMs, ...s});
      });
    } catch {}
  }, 1000);
  window.campfireLatency = {
    capture: () => {
      const epochBase = Date.now() - (ctx?.currentTime ?? 0) * 1000;
      const tx = [];
      if (toneStart !== undefined) {
        for (let t = toneStart; t <= ctx.currentTime; t += period) {
          tx.push({direction: "tx", epochMs: epochBase + t * 1000});
        }
      }
      return {state: pc?.connectionState, sampleRate: ctx?.sampleRate, outputLatency: ctx?.outputLatency, baseLatency: ctx?.baseLatency, rows, tones: tx.concat(rx)};
    }
  };
  return "ready";
})()
