/**
 * The viewer socket, split in two (ADR-0039 §5 and its contract): the screen's own protocol travels as binary frames,
 * which go to the screen client (noVNC) through this raw channel; the gateway's control messages travel as text frames
 * (`{"type": "control", "holder": "none" | "you" | "other"}`, with `"ready": false` when control came before the stopped run
 * had ended, and `"reset_ok": false` when that run's reset couldn't empty the browser; an absent field means true; and
 * `"reconnecting": true` while the desktop's screen is away and the holder keeps control, ADR-0039 §6 amended 19 Dec
 * 2026),
 * which go to `onControl`, and the page's own
 * (`take_over`, `hand_back`) go out the same way. The screen client never sees a text frame.
 *
 * `{"type": "screen_back"}` says that the desktop's screen came back on a connection of its own (WEB-U-725): this channel
 * is over, and `onBack` attaches the next one to the same socket for a screen client that begins anew. A client that went
 * on couldn't read it: its decoders keep state for a whole connection, and the old one may have ended inside a picture.
 */
export type Holder = "none" | "you" | "other";

export class ScreenChannel {
  onopen: ((event: Event) => void) | null = null;
  onclose: ((event: CloseEvent) => void) | null = null;
  onerror: ((event: Event) => void) | null = null;

  constructor(
    private readonly socket: WebSocket,
    private readonly onControl: (
      holder: Holder,
      grant: { ready: boolean; resetOk: boolean; screenAway: boolean },
    ) => void,
    private readonly onBack: () => void = () => undefined,
    /** Follows another channel on the same socket: the screen that came back, whose last picture is still shown. */
    readonly follows = false,
  ) {
    socket.binaryType = "arraybuffer";
    socket.addEventListener("open", (event) => this.onopen?.(event));
    socket.addEventListener("close", (event) => {
      if (!this.replaced) this.onclose?.(event);
    });
    socket.addEventListener("error", (event) => {
      if (!this.replaced) this.onerror?.(event);
    });
    socket.addEventListener("message", (event: MessageEvent) => {
      if (this.replaced) return;
      if (typeof event.data === "string") this.control(event.data);
      // While held frames wait for their hand-over, a new one queues behind them, so the order stays the server's.
      else if (this.receiver && this.held.length === 0) this.receiver(event);
      else this.held.push(event);
    });
  }

  /**
   * The screen client's receiver. The server speaks first, as soon as the socket opens, and the client (loaded when the
   * panel first shows) may attach later: what came before it is held and handed over, in order, once the attaching call
   * has returned. Never inside it: noVNC sets its receiver first and only then, in the same call, starts its handshake on
   * an open socket, so a frame it got in between failed the connection ("Unknown init state") and the panel kept
   * reconnecting (WEB-U-377).
   */
  private receiver: ((event: MessageEvent) => void) | null = null;
  private held: MessageEvent[] = [];
  get onmessage(): ((event: MessageEvent) => void) | null {
    return this.receiver;
  }
  set onmessage(receiver: ((event: MessageEvent) => void) | null) {
    this.receiver = receiver;
    if (!receiver || this.held.length === 0) return;
    queueMicrotask(() => {
      // A receiver set since then takes the held frames with its own hand-over.
      if (this.receiver !== receiver) return;
      const held = this.held;
      this.held = [];
      for (const event of held) receiver(event);
    });
  }

  /** The next channel has the socket: nothing reaches this one's screen client any more, and nothing leaves it. */
  replaced = false;

  /** Tells the gateway that a new screen client begins on this channel: the next binary frame is the new screen's. */
  begin() {
    this.socket.send(JSON.stringify({ type: "screen_ready" }));
  }

  /** A control frame the page knows; anything else is ignored (the gateway owns the contract). */
  private control(text: string) {
    let value: unknown;
    try {
      value = JSON.parse(text) as unknown;
    } catch {
      return;
    }
    if (typeof value !== "object" || value === null) return;
    if (Reflect.get(value, "type") === "screen_back") {
      this.replaced = true;
      this.held = [];
      this.onBack();
      return;
    }
    if (Reflect.get(value, "type") === "control") {
      const holder: unknown = Reflect.get(value, "holder");
      if (holder === "none" || holder === "you" || holder === "other")
        this.onControl(holder, {
          ready: Reflect.get(value, "ready") !== false,
          resetOk: Reflect.get(value, "reset_ok") !== false,
          screenAway: Reflect.get(value, "reconnecting") === true,
        });
    }
  }

  /** The page's own messages: Take over and Hand back. */
  ask(type: "take_over" | "hand_back") {
    if (this.socket.readyState === WebSocket.OPEN)
      this.socket.send(JSON.stringify({ type }));
  }

  // The rest is what the screen client needs of a raw channel.
  get binaryType(): BinaryType {
    return this.socket.binaryType;
  }
  set binaryType(value: BinaryType) {
    this.socket.binaryType = value;
  }
  get protocol(): string {
    return this.socket.protocol;
  }
  get readyState(): number {
    return this.socket.readyState;
  }
  send(data: ArrayBufferLike | ArrayBufferView | Blob | string) {
    if (!this.replaced) this.socket.send(data);
  }
  close(code?: number, reason?: string) {
    if (!this.replaced) {
      this.socket.close(code, reason);
      return;
    }
    // The socket stays the next channel's; this one's client hears its close, so it ends at once.
    queueMicrotask(() => this.onclose?.(new CloseEvent("close")));
  }
}
