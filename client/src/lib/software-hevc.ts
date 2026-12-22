import { decoderSource } from "./hevc-bundle.ts";
// Isolate the CPU decoder from input, audio, WebSocket traffic and compositing.
export function hasSoftwareHEVC() {
  return typeof Worker !== "undefined" && typeof WebAssembly !== "undefined" &&
    typeof VideoFrame !== "undefined" && typeof EncodedVideoChunk !== "undefined";
}

export class SoftwareHEVC {
  private worker: Worker;
  private url: string;
  state: CodecState = "configured";
  decodeQueueSize = 0;
  private deadline?: ReturnType<typeof setTimeout>;
  private callbacks: VideoDecoderInit;
  constructor(callbacks: VideoDecoderInit) {
    this.callbacks=callbacks;
    this.url = URL.createObjectURL(new Blob([decoderSource],{type:"text/javascript"}));
    try { this.worker = new Worker(this.url); }
    catch(e) { URL.revokeObjectURL(this.url); throw e; }
    this.worker.onerror = e => this.fail("Worker: "+e.message);
    this.worker.onmessage = ({data}) => {
      if (this.state === "closed") return;
      if (data.error) return this.fail(data.error);
      if (data.done) { this.decodeQueueSize--; return; }
      const {width,height,timestamp,bytes}=data;
      try {
        const frame = new VideoFrame(bytes, { format:"I420", codedWidth:width,codedHeight:height,timestamp,
          colorSpace:{primaries:"bt709",transfer:"bt709",matrix:"bt709",fullRange:false} });
        clearTimeout(this.deadline);
        this.deadline=undefined;
        this.callbacks.output(frame);
      } catch (e) { this.fail("VideoFrame: "+String(e)); }
    };
  }
  private fail(reason:string) {
    if (this.state==="closed") return;
    this.close();
    this.callbacks.error(new DOMException(reason,"EncodingError"));
  }
  close(){
    this.state="closed";
    clearTimeout(this.deadline);
    this.worker.terminate();
    URL.revokeObjectURL(this.url);
  }
  decode(chunk:EncodedVideoChunk){
    const bytes=new Uint8Array(chunk.byteLength);
    chunk.copyTo(bytes);
    this.decodeQueueSize++;
    this.deadline ??= setTimeout(()=>this.fail("HEVC output timeout"),5000);
    this.worker.postMessage({bytes,timestamp:chunk.timestamp},[bytes.buffer]);
  }
}
