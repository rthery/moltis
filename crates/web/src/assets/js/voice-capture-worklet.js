// Batches microphone samples into 20 ms frames for the voice conversation.
class VoiceCapture extends AudioWorkletProcessor {
	constructor() {
		super();
		this.frame = new Float32Array(Math.round(sampleRate / 50));
		this.length = 0;
	}

	process(inputs) {
		const input = inputs[0]?.[0];
		if (!input) return true;
		let read = 0;
		while (read < input.length) {
			const count = Math.min(input.length - read, this.frame.length - this.length);
			this.frame.set(input.subarray(read, read + count), this.length);
			this.length += count;
			read += count;
			if (this.length < this.frame.length) break;
			this.port.postMessage(this.frame);
			this.length = 0;
		}
		return true;
	}
}

registerProcessor("voice-capture", VoiceCapture);
