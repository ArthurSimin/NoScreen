package io.noscreen.receiver;

import java.io.DataInputStream;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.util.Arrays;

final class Wire {
    private static final byte[] MAGIC = { 'N', 'S', '0', '3' };
    static final int INPUT_BYTES = 10;
    static final int MAX_FRAME_BYTES = 4 * 1024 * 1024;
    static final int FORMAT_CHANGE = -1;
    static final int CONTROL_ALLOWED = 1;
    static final int CAN_ROTATE = 2;

    static final int ABSOLUTE = 1;
    static final int RELATIVE = 2;
    static final int BUTTON = 3;
    static final int SCROLL = 4;
    static final int KEY = 5;
    static final int ORIENTATION = 6;
    static final int RESET = 7;

    static byte[] videoHello(byte[] credentials, int width, int height, int refresh, boolean portrait) {
        return ByteBuffer.allocate(27).put(MAGIC).put((byte) 0).put(credentials, 0, 16)
                .putShort((short) width).putShort((short) height)
                .put((byte) refresh).put((byte) (portrait ? 1 : 0)).array();
    }

    static byte[] controlHello(byte[] credentials, byte[] nonce) {
        return ByteBuffer.allocate(37).put(MAGIC).put((byte) 1).put(credentials, 0, 16).put(nonce).array();
    }

    static void readMagic(DataInputStream input) throws IOException {
        byte[] magic = new byte[MAGIC.length];
        input.readFully(magic);
        if (!Arrays.equals(magic, MAGIC)) {
            throw new IOException("Update NoScreen on the computer and phone to matching versions.");
        }
    }

    static Format readFormat(DataInputStream input) throws IOException {
        int width = input.readUnsignedShort();
        int height = input.readUnsignedShort();
        int fps = input.readUnsignedByte();
        if (Math.min(width, height) < 2 || Math.min(width, height) > 1080
                || Math.max(width, height) > 1920 || width % 2 != 0 || height % 2 != 0
                || fps < 1 || fps > 60) {
            throw new IOException("The computer sent an unsupported display format.");
        }
        return new Format(width, height, fps);
    }

    static final class Format {
        final int width;
        final int height;
        final int fps;

        Format(int width, int height, int fps) {
            this.width = width;
            this.height = height;
            this.fps = fps;
        }
    }

    static final class Event {
        final int type;
        final int flags;
        final int a;
        final int b;

        Event(int type, int flags, int a, int b) {
            this.type = type;
            this.flags = flags;
            this.a = a;
            this.b = b;
        }

        void writeTo(ByteBuffer packet) {
            packet.put((byte) type).put((byte) flags).putInt(a).putInt(b);
        }

        boolean motion() {
            return type == ABSOLUTE || type == RELATIVE || type == SCROLL;
        }
    }

    private Wire() {}
}
