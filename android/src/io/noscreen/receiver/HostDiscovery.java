package io.noscreen.receiver;

import android.content.Context;
import android.net.nsd.NsdManager;
import android.net.nsd.NsdServiceInfo;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;

import java.net.Inet4Address;
import java.net.InetAddress;
import java.nio.charset.StandardCharsets;
import java.util.ArrayDeque;
import java.util.LinkedHashMap;
import java.util.Map;

@SuppressWarnings("deprecation")
final class HostDiscovery {
    interface Listener {
        void changed();
    }

    static final class Host {
        final String name;
        final String address;
        final int port;
        final String fingerprint;

        Host(String name, String address, int port, String fingerprint) {
            this.name = name;
            this.address = address;
            this.port = port;
            this.fingerprint = fingerprint;
        }
    }

    private static final class Lookup {
        final NsdServiceInfo service;
        final int attempt;

        Lookup(NsdServiceInfo service, int attempt) {
            this.service = service;
            this.attempt = attempt;
        }
    }

    private static final String TYPE = "_noscreen._tcp.";
    private final NsdManager manager;
    private final Listener listener;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ArrayDeque<Lookup> pending = new ArrayDeque<>();
    private final Map<String, NsdServiceInfo> visible = new LinkedHashMap<>();
    final Map<String, Host> hosts = new LinkedHashMap<>();
    private Discovery discovery;
    private NsdManager.ResolveListener resolver;
    boolean unavailable;

    HostDiscovery(Context context, Listener listener) {
        manager = (NsdManager) context.getSystemService(Context.NSD_SERVICE);
        this.listener = listener;
    }

    void start() {
        if (discovery != null) return;
        unavailable = manager == null;
        if (unavailable) return;
        Discovery current = new Discovery();
        discovery = current;
        try {
            manager.discoverServices(TYPE, NsdManager.PROTOCOL_DNS_SD, current);
        } catch (IllegalArgumentException | IllegalStateException | SecurityException error) {
            startFailed(current);
        }
    }

    void stop() {
        Discovery current = discovery;
        discovery = null;
        pending.clear();
        visible.clear();
        hosts.clear();
        if (resolver != null && Build.VERSION.SDK_INT >= 34) {
            try { manager.stopServiceResolution(resolver); }
            catch (IllegalArgumentException | IllegalStateException ignored) {}
            resolver = null;
        }
        if (current == null) return;
        try { manager.stopServiceDiscovery(current); }
        catch (IllegalArgumentException | IllegalStateException ignored) {}
    }

    private void startFailed(Discovery current) {
        if (discovery != current) return;
        stop();
        unavailable = true;
        listener.changed();
    }

    private void found(Discovery current, NsdServiceInfo info) {
        if (discovery != current) return;
        if (visible.containsKey(info.getServiceName())) return;
        visible.put(info.getServiceName(), info);
        pending.add(new Lookup(info, 0));
        resolveNext();
    }

    private void lost(Discovery current, NsdServiceInfo info) {
        if (discovery != current) return;
        String name = info.getServiceName();
        NsdServiceInfo previous = visible.remove(name);
        java.util.Iterator<Lookup> iterator = pending.iterator();
        while (iterator.hasNext()) {
            if (iterator.next().service == previous) iterator.remove();
        }
        if (hosts.remove(name) != null) listener.changed();
    }

    private void resolveNext() {
        if (discovery == null || resolver != null || pending.isEmpty()) return;
        Lookup lookup = pending.removeFirst();
        resolve(lookup.service, lookup.attempt);
    }

    private void resolve(NsdServiceInfo requested, int attempt) {
        resolver = new NsdManager.ResolveListener() {
            @Override public void onResolveFailed(NsdServiceInfo info, int error) {
                main.post(() -> complete(this, requested, null, attempt));
            }

            @Override public void onServiceResolved(NsdServiceInfo info) {
                main.post(() -> complete(this, requested, info, attempt));
            }
        };
        try {
            manager.resolveService(requested, resolver);
        } catch (IllegalArgumentException | IllegalStateException | SecurityException error) {
            complete(resolver, requested, null, attempt);
        }
    }

    private void complete(NsdManager.ResolveListener callback, NsdServiceInfo requested,
            NsdServiceInfo result, int attempt) {
        if (resolver != callback) return;
        resolver = null;
        String name = requested.getServiceName();
        if (visible.get(name) == requested) {
            if (result != null) {
                Host host = resolvedHost(result);
                if (host != null) {
                    hosts.put(name, host);
                    listener.changed();
                }
            } else if (attempt == 0) {
                main.postDelayed(() -> {
                    if (visible.get(name) == requested) {
                        pending.add(new Lookup(requested, 1));
                        resolveNext();
                    }
                }, 400);
            }
        }
        resolveNext();
    }

    private static Host resolvedHost(NsdServiceInfo info) {
        byte[] version = info.getAttributes().get("v");
        byte[] identity = info.getAttributes().get("id");
        if (version == null || version.length != 1 || version[0] != '3' || identity == null) return null;
        String fingerprint = new String(identity, StandardCharsets.US_ASCII);
        if (!fingerprint.matches("[A-Za-z0-9_-]{43}")) return null;

        InetAddress address = null;
        if (Build.VERSION.SDK_INT >= 34) {
            for (InetAddress candidate : info.getHostAddresses()) {
                if (address == null || candidate instanceof Inet4Address) address = candidate;
                if (candidate instanceof Inet4Address) break;
            }
        } else {
            address = info.getHost();
        }
        if (address == null || address.isLoopbackAddress() || address.isAnyLocalAddress()
                || info.getPort() < 1 || info.getPort() > 65535) return null;
        return new Host(info.getServiceName(), address.getHostAddress(), info.getPort(), fingerprint);
    }

    private final class Discovery implements NsdManager.DiscoveryListener {
        @Override public void onDiscoveryStarted(String type) {}

        @Override public void onStartDiscoveryFailed(String type, int error) {
            main.post(() -> startFailed(this));
        }

        @Override public void onServiceFound(NsdServiceInfo info) {
            main.post(() -> found(this, info));
        }

        @Override public void onServiceLost(NsdServiceInfo info) {
            main.post(() -> lost(this, info));
        }

        @Override public void onDiscoveryStopped(String type) {}

        @Override public void onStopDiscoveryFailed(String type, int error) {}
    }
}
