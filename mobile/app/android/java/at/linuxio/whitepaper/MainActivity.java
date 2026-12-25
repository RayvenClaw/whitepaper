package at.linuxio.whitepaper;

import android.app.KeyguardManager;
import android.app.NativeActivity;
import android.content.ClipData;
import android.content.ContentResolver;
import android.content.Intent;
import android.content.res.Configuration;
import android.database.Cursor;
import android.graphics.Bitmap;
import android.graphics.ImageDecoder;
import android.hardware.biometrics.BiometricManager;
import android.hardware.biometrics.BiometricPrompt;
import android.hardware.display.DisplayManager;
import android.net.ConnectivityManager;
import android.net.Network;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.CancellationSignal;
import android.provider.DocumentsContract.Document;
import android.provider.OpenableColumns;
import android.view.Display;
import android.view.WindowManager;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.lang.ref.WeakReference;
import java.util.ArrayList;
import java.util.List;
import java.util.UUID;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** The window. Slint draws in it; this class passes on what only an activity is told. */
public final class MainActivity extends NativeActivity {
    private static final ExecutorService COPY = Executors.newSingleThreadExecutor();
    /** The actions in res/xml/shortcuts.xml. */
    static final String SHORTCUT = "at.linuxio.whitepaper.shortcut.";
    private ConnectivityManager.NetworkCallback network;

    @Override
    protected void onCreate(Bundle state) {
        // before the native side runs: it asks for the phone's state at once
        Bridge.activity = new WeakReference<>(this);
        Bridge.init(this);
        // before anything is drawn
        secure();
        super.onCreate(state);
        // Android 15 draws every app behind the system bars; doing so before keeps one behaviour
        if (Build.VERSION.SDK_INT >= 30) {
            getWindow().setDecorFitsSystemWindows(false);
            // also beside and below the camera; otherwise the window may start under it, and the space
            // the screens leave free for it would be there twice
            WindowManager.LayoutParams p = getWindow().getAttributes();
            p.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS;
            getWindow().setAttributes(p);
        }
        smooth();
        // on a re-creation the intent is the old one, already handled
        if (state == null) shared(getIntent());
        network = new ConnectivityManager.NetworkCallback() {
            @Override
            public void onAvailable(Network n) {
                Bridge.event("network", "");
            }
        };
        getSystemService(ConnectivityManager.class).registerDefaultNetworkCallback(network);
    }

    @Override
    protected void onDestroy() {
        getSystemService(ConnectivityManager.class).unregisterNetworkCallback(network);
        super.onDestroy();
    }

    @Override
    protected void onResume() {
        super.onResume();
        Bridge.event("resumed", "");
    }

    @Override
    protected void onPause() {
        Bridge.event("paused", "");
        super.onPause();
    }

    /** As many pictures a second as the screen can show; some phones give an app like this one only 60. */
    private void smooth() {
        Display d = getSystemService(DisplayManager.class).getDisplay(Display.DEFAULT_DISPLAY);
        Display.Mode now = d.getMode(), best = now;
        for (Display.Mode m : d.getSupportedModes()) {
            boolean same = m.getPhysicalWidth() == now.getPhysicalWidth() && m.getPhysicalHeight() == now.getPhysicalHeight();
            if (same && m.getRefreshRate() > best.getRefreshRate()) best = m;
        }
        WindowManager.LayoutParams p = getWindow().getAttributes();
        p.preferredDisplayModeId = best.getModeId();
        getWindow().setAttributes(p);
    }

    void secure() {
        if (Bridge.prefs().getBoolean("secure", false)) {
            getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
        } else {
            getWindow().clearFlags(WindowManager.LayoutParams.FLAG_SECURE);
        }
    }

    /** Asks for finger, face or, as an alternative, the PIN of the phone. */
    @SuppressWarnings("deprecation")
    void unlock() {
        if (Build.VERSION.SDK_INT < 29) {
            // the system's own page for the PIN, which takes the finger, too
            Intent i = getSystemService(KeyguardManager.class).createConfirmDeviceCredentialIntent(null, null);
            if (i == null) Bridge.event("unlocked", "");
            else startActivityForResult(i, Bridge.UNLOCK);
            return;
        }
        BiometricPrompt.Builder b = new BiometricPrompt.Builder(this).setTitle(getString(R.string.unlock));
        if (Build.VERSION.SDK_INT >= 30) {
            b.setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_WEAK
                    | BiometricManager.Authenticators.DEVICE_CREDENTIAL);
        } else {
            b.setDeviceCredentialAllowed(true);
        }
        b.build().authenticate(new CancellationSignal(), getMainExecutor(), new BiometricPrompt.AuthenticationCallback() {
            @Override
            public void onAuthenticationSucceeded(BiometricPrompt.AuthenticationResult r) {
                Bridge.event("unlocked", "1");
            }

            @Override
            public void onAuthenticationError(int code, CharSequence message) {
                Bridge.event("unlocked", "");
            }
        });
    }

    @Override
    protected void onNewIntent(Intent i) {
        super.onNewIntent(i);
        shared(i);
    }

    @Override
    public void onConfigurationChanged(Configuration c) {
        super.onConfigurationChanged(c);
        Bridge.event("dark", "");
    }

    /** Keys the native side does not use come back here. */
    @Override
    @SuppressWarnings("deprecation")
    public void onBackPressed() {
        Bridge.event("back", "");
    }

    @SuppressWarnings("deprecation")
    private void shared(Intent i) {
        if (i == null || i.getAction() == null) return;
        if (i.getAction().startsWith(SHORTCUT)) {
            Bridge.event("shortcut", i.getAction().substring(SHORTCUT.length()));
            return;
        }
        List<Uri> l = new ArrayList<>();
        if (i.getAction().equals(Intent.ACTION_SEND)) {
            Uri u = i.getParcelableExtra(Intent.EXTRA_STREAM);
            if (u != null) l.add(u);
        } else if (i.getAction().equals(Intent.ACTION_SEND_MULTIPLE)) {
            List<Uri> m = i.getParcelableArrayListExtra(Intent.EXTRA_STREAM);
            if (m != null) l.addAll(m);
        } else {
            return;
        }
        copy(l, "files", false);
    }

    @Override
    protected void onActivityResult(int code, int result, Intent data) {
        super.onActivityResult(code, result, data);
        if (code == Bridge.PHOTO) {
            // also when cancelled: the file shows whether there is a photo
            Bridge.event("photo", "");
            return;
        }
        if (code == Bridge.UNLOCK) {
            Bridge.event("unlocked", result == RESULT_OK ? "1" : "");
            return;
        }
        if (result != RESULT_OK || data == null) return;
        switch (code) {
            case Bridge.FILES:
            case Bridge.NOTES:
            case Bridge.PICTURES: {
                List<Uri> l = new ArrayList<>();
                ClipData c = data.getClipData();
                if (c != null) {
                    for (int n = 0; n < c.getItemCount(); n++) l.add(c.getItemAt(n).getUri());
                } else if (data.getData() != null) {
                    l.add(data.getData());
                }
                copy(l, code == Bridge.FILES ? "files" : code == Bridge.NOTES ? "notes" : "pictures", code == Bridge.PICTURES);
                break;
            }
            case Bridge.BACKUP_TO:
                if (data.getData() != null) Bridge.event("backup-to", data.getData().toString());
                break;
            case Bridge.SAVE_TO:
                if (data.getData() != null) Bridge.event("save-to", data.getData().toString());
                break;
            case Bridge.IMPORT_FROM:
                if (data.getData() != null) {
                    try {
                        Bridge.event("import-from", new JSONObject()
                                .put("uri", data.getData().toString())
                                .put("name", name(data.getData(), OpenableColumns.DISPLAY_NAME, "export.zip"))
                                .toString());
                    } catch (JSONException e) {
                        Bridge.event("problem", "This file cannot be used.");
                    }
                }
                break;
            case Bridge.RESTORE_FROM:
                if (data.getData() != null) Bridge.event("restore-from", data.getData().toString());
                break;
            case Bridge.FOLDER:
                try {
                    Bridge.setFolder(data.getData());
                    Bridge.event("folder", name(Bridge.folderDocument(), Document.COLUMN_DISPLAY_NAME, "Folder"));
                } catch (Exception e) {
                    Bridge.event("problem", "This folder cannot be used.");
                }
                break;
            default:
        }
    }

    /** Access to what was chosen ends with this activity, so everything is copied first. */
    private void copy(List<Uri> l, String kind, boolean pictures) {
        COPY.execute(() -> {
            JSONArray out = new JSONArray();
            int failed = 0;
            File dir = new File(getFilesDir(), "incoming");
            dir.mkdirs();
            for (Uri u : l) {
                // a file: address or our own provider could name this app's private files
                if (!ContentResolver.SCHEME_CONTENT.equals(u.getScheme()) || ours(u)) {
                    failed++;
                    continue;
                }
                File to = new File(dir, UUID.randomUUID().toString());
                try {
                    String mime = getContentResolver().getType(u);
                    if (mime == null) mime = "application/octet-stream";
                    if (pictures && !mime.matches("image/(jpeg|png|webp)")) convert(u, to);
                    else copy(u, to);
                    out.put(new JSONObject()
                            .put("path", to.getAbsolutePath())
                            .put("name", name(u, OpenableColumns.DISPLAY_NAME, "document"))
                            .put("mime", mime));
                } catch (IOException | JSONException | RuntimeException e) {
                    to.delete();
                    failed++;
                }
            }
            if (out.length() > 0) Bridge.event(kind, out.toString());
            if (failed > 0) {
                Bridge.event("problem", failed == 1 ? "One file could not be read." : failed + " files could not be read.");
            }
        });
    }

    /** Android also takes an address with a user in front, content://0@authority/. */
    private static boolean ours(Uri u) {
        String a = u.getAuthority();
        if (a == null) return true;
        a = a.substring(a.lastIndexOf('@') + 1);
        return Files.AUTHORITY.equals(a) || Library.AUTHORITY.equals(a);
    }

    private void copy(Uri u, File to) throws IOException {
        try (InputStream in = getContentResolver().openInputStream(u);
                OutputStream out = new FileOutputStream(to)) {
            if (in == null) throw new IOException();
            byte[] b = new byte[256 * 1024];
            for (int n; (n = in.read(b)) > 0; ) out.write(b, 0, n);
        }
    }

    /** HEIC and other formats only Android can read become JPEG. */
    private void convert(Uri u, File to) throws IOException {
        Bitmap b = ImageDecoder.decodeBitmap(ImageDecoder.createSource(getContentResolver(), u), (d, info, s) -> {
            d.setAllocator(ImageDecoder.ALLOCATOR_SOFTWARE);
            int side = Math.max(info.getSize().getWidth(), info.getSize().getHeight());
            d.setTargetSampleSize(Math.max(1, side / 4000));
        });
        try (OutputStream out = new FileOutputStream(to)) {
            if (!b.compress(Bitmap.CompressFormat.JPEG, 95, out)) throw new IOException();
        } finally {
            b.recycle();
        }
    }

    private String name(Uri u, String column, String fallback) {
        try (Cursor q = getContentResolver().query(u, new String[] {column}, null, null, null)) {
            if (q != null && q.moveToFirst() && q.getString(0) != null) return q.getString(0);
        } catch (RuntimeException e) {
            // a provider without names
        }
        return fallback;
    }
}
