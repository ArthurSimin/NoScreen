package io.noscreen.receiver;

import android.util.Base64;

import java.net.URI;
import java.util.Arrays;

final class Pairing {
    static final int BASE64_FLAGS = Base64.URL_SAFE | Base64.NO_PADDING | Base64.NO_WRAP;
    final String host;
    final int port;
    final byte[] credentials;

    private Pairing(String host, int port, byte[] credentials) {
        this.host = host;
        this.port = port;
        this.credentials = credentials;
    }

    static Pairing parse(String link) {
        URI uri = URI.create(link.trim());
        String path = uri.getRawPath();
        if (!"noscreen".equals(uri.getScheme()) || uri.getHost() == null
                || uri.getPort() < 1 || uri.getPort() > 65535 || path == null
                || !path.matches("/[A-Za-z0-9_-]{64}") || uri.getRawUserInfo() != null
                || uri.getRawQuery() != null || uri.getRawFragment() != null) {
            throw new IllegalArgumentException("Invalid pairing link.");
        }
        return new Pairing(uri.getHost(), uri.getPort(), Base64.decode(path.substring(1), BASE64_FLAGS));
    }

    static Pairing fromDiscovery(String host, int port, String encoded) {
        if (!encoded.matches("[A-Za-z0-9_-]{64}")) {
            throw new IllegalArgumentException("Invalid pairing credentials.");
        }
        return new Pairing(host, port, Base64.decode(encoded, BASE64_FLAGS));
    }

    boolean isLoopback() {
        return "localhost".equalsIgnoreCase(host) || host.startsWith("127.")
                || "::1".equals(host) || "[::1]".equals(host)
                || "0:0:0:0:0:0:0:1".equals(host) || "[0:0:0:0:0:0:0:1]".equals(host);
    }

    String encodedCredentials() {
        return Base64.encodeToString(credentials, BASE64_FLAGS);
    }

    String fingerprint() {
        return Base64.encodeToString(certificatePin(), BASE64_FLAGS);
    }

    byte[] certificatePin() {
        return Arrays.copyOfRange(credentials, 16, 48);
    }
}
