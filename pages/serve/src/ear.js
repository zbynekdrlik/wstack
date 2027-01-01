// For the test of picture and sound: says when a beep begins. Only the audio thread knows that.
registerProcessor('ear', class extends AudioWorkletProcessor {
  process([[left]]) {
    const first = left?.findIndex((x) => Math.abs(x) > 0.05) ?? -1;
    if (first >= 0) this.port.postMessage(currentTime + first / sampleRate);
    return true;
  }
});
