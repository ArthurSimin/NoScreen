package io.noscreen.receiver;

import java.io.ByteArrayInputStream;
import java.io.DataInputStream;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.util.Arrays;

public final class WireTest {
    public static void main(String[] args) throws IOException {
        videoHelloAdvertisesPortrait();
        controlHelloIncludesVideoNonce();
        absoluteCoordinatesAndSignedDeltasUseNetworkOrder();
        mirroredShapeCanRotateAndOversizedFramesAreRejected();
        motionCoalescingPreservesButtonOrder();
        System.out.println("Android wire and input queue checks passed");
    }

    private static void videoHelloAdvertisesPortrait() {
        byte[] bytes = Wire.videoHello(new byte[48], 2400, 1080, 120, true);
        check(bytes.length == 27, "Incorrect video hello size");
        check(Arrays.equals(Arrays.copyOf(bytes, 5), new byte[] { 'N', 'S', '0', '3', 0 }),
                "Incorrect video stream prefix");
        check(Arrays.equals(Arrays.copyOfRange(bytes, 21, 27),
                new byte[] { 9, 96, 4, 56, 120, 1 }), "Physical panel or orientation changed on wire");
    }

    private static void controlHelloIncludesVideoNonce() {
        byte[] token = new byte[48];
        byte[] nonce = new byte[16];
        Arrays.fill(token, (byte) 91);
        Arrays.fill(nonce, (byte) 32);
        byte[] control = Wire.controlHello(token, nonce);
        check(control.length == 37 && control[4] == 1
                && control[5] == 91 && control[20] == 91
                && control[21] == 32 && control[36] == 32, "Control connection cannot identify its video session");
    }

    private static void absoluteCoordinatesAndSignedDeltasUseNetworkOrder() {
        ByteBuffer packet = ByteBuffer.allocate(20);
        new Wire.Event(Wire.ABSOLUTE, 0, 65535, 0).writeTo(packet);
        new Wire.Event(Wire.RELATIVE, 0, 256, -512).writeTo(packet);
        check(Arrays.equals(packet.array(), new byte[] {
                1, 0, 0, 0, -1, -1, 0, 0, 0, 0,
                2, 0, 0, 0, 1, 0, -1, -1, -2, 0
        }), "Input packet must preserve signed slider and mouse deltas");
    }

    private static void mirroredShapeCanRotateAndOversizedFramesAreRejected() throws IOException {
        Wire.Format portrait = Wire.readFormat(new DataInputStream(
                new ByteArrayInputStream(new byte[] { 4, 56, 7, -128, 60 })));
        check(portrait.width == 1080 && portrait.height == 1920 && portrait.fps == 60,
                "A valid 1080x1920 portrait mode was rejected");
        try {
            Wire.readFormat(new DataInputStream(
                    new ByteArrayInputStream(new byte[] { 4, 57, 7, -128, 60 })));
            throw new AssertionError("Oversized portrait modes must be rejected");
        } catch (IOException expected) {}
    }

    private static void motionCoalescingPreservesButtonOrder() {
        InputQueue queue = new InputQueue();
        ByteBuffer packet = ByteBuffer.allocate(40);
        queue.offer(new Wire.Event(Wire.ABSOLUTE, 0, 2000, 1000));
        queue.offer(new Wire.Event(Wire.ABSOLUTE, 0, 3000, 4000));
        queue.offer(new Wire.Event(Wire.BUTTON, 1, 272, 0));
        queue.offer(new Wire.Event(Wire.RELATIVE, 0, 256, -512));
        queue.offer(new Wire.Event(Wire.RELATIVE, 0, -512, 256));
        queue.offer(new Wire.Event(Wire.BUTTON, 0, 272, 0));
        queue.drainTo(packet);
        packet.flip();
        check(packet.get() == 1 && packet.get() == 0 && packet.getInt() == 3000 && packet.getInt() == 4000,
                "Absolute movement must collapse to the last position");
        check(packet.get() == 3 && packet.get() == 1 && packet.getInt() == 272 && packet.getInt() == 0,
                "A button press must follow all preceding motion");
        check(packet.get() == 2 && packet.get() == 0 && packet.getInt() == -256 && packet.getInt() == -256,
                "Relative motion must accumulate without losing deltas");
        check(packet.get() == 3 && packet.get() == 0 && packet.getInt() == 272 && packet.getInt() == 0,
                "A button release must follow the drag");
    }

    private static void check(boolean condition, String message) {
        if (!condition) throw new AssertionError(message);
    }
}
