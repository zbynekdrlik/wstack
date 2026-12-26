// The last thing before the ear: nothing leaves louder than -1 dBFS, whatever
// the volume. It turns down at once and comes back slowly.
const CEILING = 10 ** (-1 / 20);
const RELEASE_S = 0.05;

// For the page, which reads this file too, to know where it is.
export function address() {
  return import.meta.url;
}

// Only beside the page, where the sound is, there is such a thing.
if (typeof AudioWorkletProcessor !== "undefined") {
  class ListenLimiter extends AudioWorkletProcessor {
    constructor() {
      super();
      this.gain = 1;
      this.release = Math.exp(-1 / (RELEASE_S * sampleRate));
    }

    process([input], [output]) {
      // Without a sound its output stays silent.
      if (input.length === 0) return true;
      // Plain loops: whatever is made here for a sample has to be cleaned away in the audio
      // thread, and the sound may stop for that.
      const release = this.release;
      let gain = this.gain;
      for (let i = 0; i < input[0].length; i++) {
        let peak = 0;
        for (let c = 0; c < input.length; c++) {
          peak = Math.max(peak, Math.abs(input[c][i]));
        }
        const target = peak > CEILING ? CEILING / peak : 1;
        gain = target < gain ? target : target + (gain - target) * release;
        for (let c = 0; c < output.length; c++) {
          output[c][i] = (c < input.length ? input[c] : input[0])[i] * gain;
        }
      }
      this.gain = gain;
      return true;
    }
  }

  registerProcessor("listen-limiter", ListenLimiter);
}
