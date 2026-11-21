package io.noscreen.receiver;

import android.media.MediaCodec;
import android.media.MediaFormat;
import android.os.Build;
import android.os.Process;
import android.util.Log;
import android.view.Display;
import android.view.Surface;

import java.io.BufferedInputStream;
import java.io.DataInputStream;
import java.io.EOFException;
import java.io.IOException;
import java.io.OutputStream;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.nio.ByteBuffer;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.security.SecureRandom;
import java.security.cert.CertificateException;
import java.security.cert.X509Certificate;
import java.util.Arrays;

import javax.net.ssl.SSLContext;
import javax.net.ssl.SSLHandshakeException;
import javax.net.ssl.SSLSocket;
import javax.net.ssl.TrustManager;
import javax.net.ssl.X509TrustManager;

final class Receiver implements Runnable {
    interface Listener {
        void ready(Wire.Format format, boolean controlAllowed, boolean canRotate);
        void formatChanged(Wire.Format format);
        void firstFrame();
        void controlUnavailable();
        void failed(String message);
    }

    private final Pairing pairing;
    private final Surface surface;
    private final Listener listener;
    private final Display.Mode panel;
    private final InputQueue input = new InputQueue();
    private volatile boolean closed;
    private volatile boolean portrait;
    private volatile int renderLeadMs;
    private volatile boolean controlConnected;
    private volatile boolean controlAllowed;
    private boolean canRotate;
    private boolean synchronizedPortrait;
    private Socket socket;
    private Socket controlSocket;

    Receiver(Pairing pairing, Surface surface, Display.Mode panel, boolean portrait, int renderLeadMs,
            Listener listener) {
        this.pairing = pairing;
        this.surface = surface;
        this.panel = panel;
        this.portrait = portrait;
        this.renderLeadMs = renderLeadMs;
        this.listener = listener;
    }

    synchronized void close() {
        closed = true;
        input.close();
        closeSocket(socket);
        closeSocket(controlSocket);
    }

    private static void closeSocket(Socket socket) {
        if (socket == null) return;
        try { socket.close(); }
        catch (IOException ignored) {}
    }

    void sendInput(int type, int flags, int a, int b) {
        if (canSendInput()) input.offer(new Wire.Event(type, flags, a, b));
    }

    boolean canSendInput() {
        return controlConnected && controlAllowed && !closed;
    }

    synchronized void setPortrait(boolean portrait) {
        this.portrait = portrait;
        syncOrientation();
    }

    private void syncOrientation() {
        if (!controlConnected || !canRotate || portrait == synchronizedPortrait) return;
        input.offer(new Wire.Event(Wire.ORIENTATION, portrait ? 1 : 0, 0, 0));
        synchronizedPortrait = portrait;
    }

    void setRenderLead(int leadMs) {
        renderLeadMs = leadMs;
    }

    @Override public void run() {
        Decoder decoder = null;
        Thread controls = null;
        try {
            SSLContext context = tlsContext();
            try (SSLSocket tls = openSocket(context, false)) {
                tls.setSoTimeout(90000);
                boolean initialPortrait = portrait;
                OutputStream outbound = tls.getOutputStream();
                outbound.write(Wire.videoHello(pairing.credentials, panel.getPhysicalWidth(),
                        panel.getPhysicalHeight(), Math.min(255, Math.round(panel.getRefreshRate())),
                        initialPortrait));
                outbound.flush();

                DataInputStream stream = new DataInputStream(new BufferedInputStream(tls.getInputStream()));
                Wire.readMagic(stream);
                Wire.Format format = Wire.readFormat(stream);
                int flags = stream.readUnsignedByte();
                controlAllowed = (flags & Wire.CONTROL_ALLOWED) != 0;
                byte[] nonce = new byte[16];
                stream.readFully(nonce);
                synchronized (this) {
                    synchronizedPortrait = initialPortrait;
                    canRotate = (flags & Wire.CAN_ROTATE) != 0;
                }
                tls.setSoTimeout(12000);
                if (controlAllowed || canRotate) {
                    controls = new Thread(() -> sendControls(context, nonce), "noscreen-controls");
                    controls.start();
                }
                configureSurface(format);
                listener.ready(format, controlAllowed, canRotate);

                byte[] data = new byte[64 * 1024];
                long previousPts = -1;
                while (!closed) {
                    int length = stream.readInt();
                    if (length == 0) continue;
                    if (length == Wire.FORMAT_CHANGE) {
                        Wire.Format next = Wire.readFormat(stream);
                        if (decoder != null) {
                            decoder.close();
                            decoder = null;
                        }
                        format = next;
                        previousPts = -1;
                        configureSurface(format);
                        listener.formatChanged(format);
                        continue;
                    }
                    if (length < 0 || length > Wire.MAX_FRAME_BYTES) {
                        throw new IOException("Invalid video frame.");
                    }
                    long ptsUs = stream.readLong();
                    if (ptsUs < 0 || ptsUs < previousPts || ptsUs > Long.MAX_VALUE / 1000) {
                        throw new IOException("Invalid video timestamp.");
                    }
                    previousPts = ptsUs;
                    if (data.length < length) data = new byte[Math.min(Wire.MAX_FRAME_BYTES, length * 2)];
                    stream.readFully(data, 0, length);
                    if (closed) break;

                    if (decoder == null) decoder = new Decoder(format, data, length);
                    decoder.feed(data, length, ptsUs);
                }
            }
        } catch (Exception error) {
            if (!closed) {
                Log.w("NoScreen", "Receiver stopped", error);
                listener.failed(failureMessage(error));
            }
        } finally {
            close();
            if (decoder != null) decoder.close();
            join(controls);
        }
    }

    private static String failureMessage(Exception error) {
        if (error instanceof SSLHandshakeException) return "This computer does not match the pairing link.";
        if (error instanceof EOFException) return "The desktop closed the connection.";
        if (error instanceof java.net.SocketTimeoutException) return "The computer did not respond.";
        return error.getMessage() == null ? "Connection lost." : error.getMessage();
    }

    private void configureSurface(Wire.Format format) {
        Log.i("NoScreen", "Video " + format.width + "x" + format.height + " at " + format.fps + " fps");
        if (Build.VERSION.SDK_INT >= 30) {
            surface.setFrameRate(format.fps, Surface.FRAME_RATE_COMPATIBILITY_FIXED_SOURCE);
        }
    }

    private SSLSocket openSocket(SSLContext context, boolean controls) throws IOException {
        Socket tcp = new Socket();
        try {
            synchronized (this) {
                if (closed) throw new IOException("Session closed.");
                if (controls) controlSocket = tcp;
                else socket = tcp;
            }
            tcp.setTcpNoDelay(true);
            if (controls) tcp.setSendBufferSize(8 * 1024);
            else tcp.setReceiveBufferSize(64 * 1024);
            tcp.connect(new InetSocketAddress(pairing.host, pairing.port), 4000);
            tcp.setSoTimeout(12000);
            SSLSocket tls = (SSLSocket) context.getSocketFactory()
                    .createSocket(tcp, pairing.host, pairing.port, true);
            tls.startHandshake();
            return tls;
        } catch (IOException | RuntimeException error) {
            closeSocket(tcp);
            throw error;
        }
    }

    private void sendControls(SSLContext context, byte[] nonce) {
        prioritizeDisplayThread();
        try (SSLSocket tls = openSocket(context, true)) {
            OutputStream outbound = tls.getOutputStream();
            outbound.write(Wire.controlHello(pairing.credentials, nonce));
            outbound.flush();
            synchronized (this) {
                controlConnected = true;
                syncOrientation();
            }
            ByteBuffer batch = ByteBuffer.allocate(Wire.INPUT_BYTES * 32);
            while (input.waitForEvents()) {
                batch.clear();
                input.drainTo(batch);
                if (batch.position() > 0) {
                    outbound.write(batch.array(), 0, batch.position());
                    outbound.flush();
                }
            }
        } catch (IOException | RuntimeException error) {
            if (!closed) {
                Log.w("NoScreen", "Control connection stopped", error);
                listener.controlUnavailable();
            }
        } catch (InterruptedException error) {
            Thread.currentThread().interrupt();
        } finally {
            controlConnected = false;
            input.close();
        }
    }

    private final class Decoder {
        private final MediaCodec codec;
        private final int fps;
        private final Thread presenter;
        private volatile long newestPtsUs;
        private volatile boolean stopped;

        Decoder(Wire.Format format, byte[] data, int length) throws IOException {
            fps = format.fps;
            codec = startDecoder(format, data, length);
            presenter = new Thread(this::present, "noscreen-present");
            presenter.start();
        }

        void feed(byte[] data, int length, long ptsUs) throws IOException {
            newestPtsUs = ptsUs;
            int inputBuffer = codec.dequeueInputBuffer(5000);
            while (inputBuffer < 0 && !closed) inputBuffer = codec.dequeueInputBuffer(5000);
            if (closed) return;
            ByteBuffer buffer = codec.getInputBuffer(inputBuffer);
            if (buffer == null || buffer.capacity() < length) {
                throw new IOException("The decoder rejected the video frame size.");
            }
            buffer.clear();
            buffer.put(data, 0, length);
            codec.queueInputBuffer(inputBuffer, 0, length, ptsUs, 0);
        }

        void present() {
            prioritizeDisplayThread();
            MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
            long period = 1000000000L / fps;
            long origin = 0;
            boolean displayed = false;
            int previousLead = -1;
            try {
                while (!stopped && !closed) {
                    int output = codec.dequeueOutputBuffer(info, 10000);
                    if (output < 0) continue;
                    long pts = info.presentationTimeUs;
                    if ((newestPtsUs - pts) > period / 1000L * 2) {
                        codec.releaseOutputBuffer(output, false);
                        continue;
                    }
                    int lead = renderLeadMs;
                    long now = System.nanoTime();
                    long target = now;
                    if (lead > 0) {
                        long leadNs = lead * 1000000L;
                        target = origin + pts * 1000L;
                        if (!displayed || lead != previousLead || target < now - period
                                || target > now + leadNs + period) {
                            target = now + leadNs;
                            origin = target - pts * 1000L;
                        }
                    }
                    previousLead = lead;
                    codec.releaseOutputBuffer(output, Math.max(now, target));
                    if (!displayed) {
                        displayed = true;
                        Log.i("NoScreen", "Submitted first video frame");
                        listener.firstFrame();
                    }
                }
            } catch (RuntimeException error) {
                if (!stopped && !closed) {
                    Log.w("NoScreen", "Display stopped", error);
                    closeReceiverAfterDecoderFailure();
                }
            }
        }

        void close() {
            stopped = true;
            join(presenter);
            try { codec.stop(); }
            catch (IllegalStateException ignored) {}
            codec.release();
        }
    }

    private void closeReceiverAfterDecoderFailure() {
        close();
        listener.failed("The Android video decoder stopped.");
    }

    private static void prioritizeDisplayThread() {
        try { Process.setThreadPriority(Process.THREAD_PRIORITY_DISPLAY); }
        catch (SecurityException ignored) {}
    }

    private static void join(Thread thread) {
        if (thread == null) return;
        try { thread.join(); }
        catch (InterruptedException ignored) { Thread.currentThread().interrupt(); }
    }

    private MediaCodec startDecoder(Wire.Format display, byte[] bytes, int length) throws IOException {
        MediaFormat format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC,
                display.width, display.height);
        format.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, Wire.MAX_FRAME_BYTES);
        format.setInteger(MediaFormat.KEY_FRAME_RATE, display.fps);
        format.setInteger(MediaFormat.KEY_OPERATING_RATE, display.fps);
        if (Build.VERSION.SDK_INT >= 30) format.setInteger(MediaFormat.KEY_LOW_LATENCY, 1);
        for (int offset = findStart(bytes, 0, length); offset < length; ) {
            int nal = offset + (bytes[offset + 2] == 0 ? 4 : 3);
            if (nal >= length) break;
            int next = findStart(bytes, nal + 1, length);
            int type = bytes[nal] & 31;
            if (type == 7 || type == 8) {
                format.setByteBuffer(type == 7 ? "csd-0" : "csd-1",
                        ByteBuffer.wrap(Arrays.copyOfRange(bytes, offset, next)));
            }
            offset = next;
        }
        MediaCodec codec = MediaCodec.createDecoderByType(MediaFormat.MIMETYPE_VIDEO_AVC);
        try {
            codec.configure(format, surface, null, 0);
            codec.start();
            Log.i("NoScreen", "Decoder: " + codec.getName());
            return codec;
        } catch (RuntimeException error) {
            codec.release();
            throw error;
        }
    }

    private static int findStart(byte[] bytes, int from, int length) {
        for (int i = from; i + 2 < length; i++) {
            if (bytes[i] == 0 && bytes[i + 1] == 0
                    && (bytes[i + 2] == 1 || (bytes[i + 2] == 0
                    && i + 3 < length && bytes[i + 3] == 1))) return i;
        }
        return length;
    }

    private SSLContext tlsContext() throws Exception {
        byte[] pin = pairing.certificatePin();
        X509TrustManager trust = new X509TrustManager() {
            @Override public void checkClientTrusted(X509Certificate[] chain, String authType)
                    throws CertificateException {
                throw new CertificateException("Client certificates are unsupported.");
            }
            @Override public void checkServerTrusted(X509Certificate[] chain, String authType)
                    throws CertificateException {
                if (chain == null || chain.length != 1) throw new CertificateException("Missing desktop certificate.");
                chain[0].checkValidity();
                try {
                    byte[] actual = MessageDigest.getInstance("SHA-256").digest(chain[0].getEncoded());
                    if (!MessageDigest.isEqual(actual, pin)) {
                        throw new CertificateException("This desktop does not match the pairing link.");
                    }
                } catch (NoSuchAlgorithmException error) {
                    throw new CertificateException(error);
                }
            }
            @Override public X509Certificate[] getAcceptedIssuers() { return new X509Certificate[0]; }
        };
        SSLContext context = SSLContext.getInstance("TLS");
        context.init(null, new TrustManager[] { trust }, new SecureRandom());
        return context;
    }
}
