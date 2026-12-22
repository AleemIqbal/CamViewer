// Average each 8 kHz sample interval, carrying fractional input samples
// between worklet calls so 44.1 kHz devices do not drift.
class MicFrames extends AudioWorkletProcessor {
  constructor() {
    super();
    this.data = new Int16Array(640);
    this.offset = 0;
    this.sum = 0;
    this.remaining = sampleRate;
  }
  process(inputs) {
    const input = inputs[0]?.[0];
    if (!input) return true;
    for (const value of input) {
      const used = Math.min(this.remaining,8000);
      this.sum += value * used;
      this.remaining -= used;
      if (this.remaining) continue;
      this.data[this.offset++] = Math.round(Math.min(1,Math.max(-1,this.sum/sampleRate))*32767);
      this.sum = value * (8000-used);
      this.remaining = sampleRate - (8000-used);
      if (this.offset === this.data.length) {
        this.port.postMessage(this.data, [this.data.buffer]);
        this.data = new Int16Array(640);
        this.offset = 0;
      }
    }
    return true;
  }
}
registerProcessor("mic-frames",MicFrames);
