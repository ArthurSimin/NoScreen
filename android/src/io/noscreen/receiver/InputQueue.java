package io.noscreen.receiver;

import java.nio.ByteBuffer;
import java.util.ArrayDeque;
import java.util.Iterator;

final class InputQueue {
    private static final int CAPACITY = 128;
    private static final int MAX_DELTA = 262144;
    private final ArrayDeque<Wire.Event> events = new ArrayDeque<>();
    private boolean closed;

    synchronized void offer(Wire.Event event) {
        if (closed) return;
        Wire.Event previous = events.peekLast();
        if (previous != null && previous.type == event.type
                && (event.motion() || event.type == Wire.ORIENTATION)) {
            events.removeLast();
            if (event.type == Wire.RELATIVE || event.type == Wire.SCROLL) {
                event = new Wire.Event(event.type, 0,
                        addDelta(previous.a, event.a), addDelta(previous.b, event.b));
            }
        } else if (events.size() == CAPACITY && !discardMotion()) {
            if (event.motion()) return;
            Wire.Event orientation = null;
            for (Wire.Event pending : events) {
                if (pending.type == Wire.ORIENTATION) orientation = pending;
            }
            events.clear();
            events.add(new Wire.Event(Wire.RESET, 0, 0, 0));
            if (orientation != null && event.type != Wire.ORIENTATION) events.add(orientation);
        }
        events.add(event);
        notifyAll();
    }

    private boolean discardMotion() {
        Iterator<Wire.Event> iterator = events.iterator();
        while (iterator.hasNext()) {
            if (iterator.next().motion()) {
                iterator.remove();
                return true;
            }
        }
        return false;
    }

    synchronized boolean waitForEvents() throws InterruptedException {
        while (events.isEmpty() && !closed) wait();
        return !closed;
    }

    synchronized void drainTo(ByteBuffer packet) {
        while (!events.isEmpty() && packet.remaining() >= Wire.INPUT_BYTES) {
            events.removeFirst().writeTo(packet);
        }
    }

    synchronized void close() {
        closed = true;
        events.clear();
        notifyAll();
    }

    private static int addDelta(int a, int b) {
        return (int) Math.max(-MAX_DELTA, Math.min(MAX_DELTA, (long) a + b));
    }
}
