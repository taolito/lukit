import type {
  LukitStreamEvent,
  LukitStreamHandle,
} from "../types/index";
import type { LukitInvokeFn } from "./standalone.js";

/**
 * 将宿主 `lukit:stream-event` 推送事件桥接为标准 `AsyncIterable<LukitStreamEvent>`，
 * 支持 `AbortSignal` 与 `for await` 提前 `break` 时自动发送 `stream.cancel`。
 */
export function createStreamHandle<TMeta extends { streamId: string }>(
  openPromise: Promise<TMeta>,
  invoke: LukitInvokeFn,
  onStreamEvent: (listener: (ev: LukitStreamEvent) => void) => () => void,
  signal?: AbortSignal
): LukitStreamHandle<TMeta> {
  let targetStreamId: string | null = null;
  let closed = false;
  let cancelled = false;
  let cancelDispatched = false;
  const bufferedBeforeId: LukitStreamEvent[] = [];
  const queue: LukitStreamEvent[] = [];
  const waiters: Array<(res: IteratorResult<LukitStreamEvent>) => void> = [];

  const wakeAllDone = () => {
    while (waiters.length > 0) {
      const resolve = waiters.shift();
      resolve?.({ value: undefined as unknown as LukitStreamEvent, done: true });
    }
  };

  const pushEvent = (ev: LukitStreamEvent) => {
    if (closed) return;
    if (ev.kind === "done" || ev.kind === "error") {
      closed = true;
    }
    if (waiters.length > 0) {
      const resolve = waiters.shift();
      resolve?.({ value: ev, done: false });
      if (closed) {
        cleanup();
        wakeAllDone();
      }
      return;
    }
    queue.push(ev);
    if (closed) {
      cleanup();
    }
  };

  const unlisten = onStreamEvent((ev) => {
    if (!ev || typeof ev.streamId !== "string") return;
    if (targetStreamId === null) {
      bufferedBeforeId.push(ev);
      return;
    }
    if (ev.streamId === targetStreamId) {
      pushEvent(ev);
    }
  });

  const dispatchCancelOnce = async (sid: string): Promise<boolean> => {
    if (cancelDispatched) return false;
    cancelDispatched = true;
    try {
      const res = await invoke("stream.cancel", { streamId: sid });
      return Boolean(res?.cancelled);
    } catch {
      return false;
    }
  };

  const cancel = async (): Promise<boolean> => {
    if (cancelled) return false;
    cancelled = true;
    closed = true;
    cleanup();
    wakeAllDone();
    try {
      const meta = await openPromise;
      return await dispatchCancelOnce(meta.streamId);
    } catch {
      return false;
    }
  };

  const onAbort = () => {
    void cancel();
  };

  const cleanup = () => {
    unlisten();
    if (signal) {
      signal.removeEventListener("abort", onAbort);
    }
  };

  if (signal) {
    if (signal.aborted) {
      void cancel();
    } else {
      signal.addEventListener("abort", onAbort, { once: true });
    }
  }

  openPromise.then(
    (meta) => {
      targetStreamId = meta.streamId;
      for (const ev of bufferedBeforeId.splice(0)) {
        if (ev.streamId === targetStreamId) {
          pushEvent(ev);
        }
      }
      if (cancelled) {
        void dispatchCancelOnce(meta.streamId);
      }
    },
    (err) => {
      pushEvent({
        streamId: "",
        kind: "error",
        error: err instanceof Error ? err.message : String(err),
        code: "OPEN_FAILED",
      });
    }
  );

  const iterator: AsyncIterator<LukitStreamEvent> = {
    next(): Promise<IteratorResult<LukitStreamEvent>> {
      if (queue.length > 0) {
        const next = queue.shift()!;
        return Promise.resolve({ value: next, done: false });
      }
      if (closed) {
        return Promise.resolve({
          value: undefined as unknown as LukitStreamEvent,
          done: true,
        });
      }
      return new Promise<IteratorResult<LukitStreamEvent>>((resolve) => {
        waiters.push(resolve);
      });
    },
    return(): Promise<IteratorResult<LukitStreamEvent>> {
      if (!closed) {
        void cancel();
      }
      return Promise.resolve({
        value: undefined as unknown as LukitStreamEvent,
        done: true,
      });
    },
  };

  return {
    meta: openPromise,
    get streamId(): Promise<string> {
      return openPromise.then((m) => m.streamId);
    },
    cancel,
    [Symbol.asyncIterator]() {
      return iterator;
    },
  };
}
