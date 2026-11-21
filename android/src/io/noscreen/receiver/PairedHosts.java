package io.noscreen.receiver;

import android.content.Context;
import android.util.AtomicFile;
import android.util.Log;

import org.json.JSONException;
import org.json.JSONObject;

import java.io.File;
import java.io.FileNotFoundException;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;

final class PairedHosts {
    private static final String PREFERRED = "preferred";
    private final AtomicFile file;
    private JSONObject values;

    PairedHosts(Context context) {
        file = new AtomicFile(new File(context.getNoBackupFilesDir(), "paired-hosts.json"));
        try {
            values = new JSONObject(new String(file.readFully(), StandardCharsets.UTF_8));
        } catch (IOException | JSONException error) {
            if (!(error instanceof FileNotFoundException)) {
                Log.w("NoScreen", "Could not read paired computers.");
            }
            values = new JSONObject();
        }
    }

    String preferred() {
        return values.optString(PREFERRED);
    }

    Pairing pairingFor(HostDiscovery.Host host) {
        String encoded = values.optString(host.fingerprint);
        if (encoded.isEmpty()) return null;
        try {
            Pairing pairing = Pairing.fromDiscovery(host.address, host.port, encoded);
            return host.fingerprint.equals(pairing.fingerprint()) ? pairing : null;
        } catch (IllegalArgumentException error) {
            return null;
        }
    }

    void remember(Pairing pairing) {
        String fingerprint = pairing.fingerprint();
        String credentials = pairing.encodedCredentials();
        if (fingerprint.equals(preferred()) && credentials.equals(values.optString(fingerprint))) return;
        FileOutputStream stream = null;
        try {
            JSONObject updated = new JSONObject(values.toString());
            updated.put(fingerprint, credentials);
            updated.put(PREFERRED, fingerprint);
            stream = file.startWrite();
            stream.write(updated.toString().getBytes(StandardCharsets.UTF_8));
            file.finishWrite(stream);
            values = updated;
        } catch (IOException | JSONException error) {
            if (stream != null) file.failWrite(stream);
            Log.w("NoScreen", "Could not save the paired computer.");
        }
    }
}
