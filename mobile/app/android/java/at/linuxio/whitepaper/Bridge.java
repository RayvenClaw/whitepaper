package at.linuxio.whitepaper;

import android.Manifest;
import android.app.KeyguardManager;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.job.JobInfo;
import android.app.job.JobScheduler;
import android.content.ClipData;
import android.content.ComponentName;
import android.content.ContentResolver;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.content.res.Configuration;
import android.database.Cursor;
import android.net.ConnectivityManager;
import android.net.NetworkCapabilities;
import android.net.Uri;
import android.os.Build;
import android.os.ParcelFileDescriptor;
import android.provider.DocumentsContract;
import android.provider.DocumentsContract.Document;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.Base64;
import android.view.HapticFeedbackConstants;
import java.io.File;
import java.io.FileNotFoundException;
import java.lang.ref.WeakReference;
import java.nio.ByteBuffer;
import java.security.KeyPairGenerator;
import java.security.KeyStore;
import java.security.PrivateKey;
import java.security.ProviderException;
import java.security.Signature;
import java.security.cert.Certificate;
import java.security.spec.ECGenParameterSpec;
import org.json.JSONArray;

/** Everything the Rust side asks of Android goes through {@link #call}, everything it is told through {@link #event}. */
final class Bridge {
    static {
        System.loadLibrary("whitepaper_app");
    }

    static final int PHOTO = 1, FILES = 2, PICTURES = 3, BACKUP_TO = 4, RESTORE_FROM = 5, FOLDER = 6, NOTES = 7, SAVE_TO = 8,
            UNLOCK = 9, ALLOW = 10, IMPORT_FROM = 11;
    /** Sending what waits; keeping the library fresh; scheduled backups. */
    static final int JOB_SEND = 1, JOB_REFRESH = 2, JOB_BACKUP = 3;

    private static final long HOUR = 3600_000L;

    private static Context app;
    static WeakReference<MainActivity> activity = new WeakReference<>(null);

    /** Called by every component before anything else; the first call starts the Rust side. */
    static synchronized void init(Context c) {
        if (app == null) {
            app = c.getApplicationContext();
            start(app.getFilesDir().getAbsolutePath());
        }
    }

    private static native void start(String dir);

    static native void event(String kind, String data);

    /** Runs a sync and a backup if one is due; true if something still waits. */
    static native boolean run();

    static native void stop();

    /** What the scanner looks for from now on: a QR code to be stored as this photo, or (empty) pages. */
    static native void lookFor(String code);

    /** One picture of the camera, its brightness and its tint; the answer is described in android.rs. */
    static native float[] look(ByteBuffer y, int stride, ByteBuffer u, ByteBuffer v, int tintStride, int tintStep, int width, int height,
            int turns, long ms);

    /** A photo was taken of what the last picture showed. */
    static native void taken();

    /** For the file picker: documents on this phone as JSON; those matching the words if there are any. */
    static native String library(String words);

    /** An answer starting with "!" is an error message. */
    static String call(String op, String a, String b, String c) {
        try {
            String r = dispatch(op, a, b, c);
            return r == null ? "" : r;
        } catch (Exception e) {
            String m = e.getMessage();
            return "!" + (m == null || m.isEmpty() ? e.getClass().getSimpleName() : m);
        }
    }

    private static String dispatch(String op, String a, String b, String c) throws Exception {
        switch (op) {
            case "network":
                return network();
            case "dark":
                return (app.getResources().getConfiguration().uiMode & Configuration.UI_MODE_NIGHT_MASK)
                        == Configuration.UI_MODE_NIGHT_YES ? "1" : "";
            case "photo":
                return ask(new Intent(app, ScanActivity.class)
                        .putExtra(ScanActivity.PATH, a)
                        .putExtra(ScanActivity.WHAT, b), PHOTO, "The scanner cannot be opened.");
            case "files":
                return ask(open("*/*").putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true), FILES, null);
            case "pictures":
                return ask(open("image/*").putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true), PICTURES, null);
            case "backup-to":
                return ask(new Intent(Intent.ACTION_CREATE_DOCUMENT)
                        .addCategory(Intent.CATEGORY_OPENABLE)
                        .setType("application/octet-stream")
                        .putExtra(Intent.EXTRA_TITLE, a), BACKUP_TO, null);
            case "restore-from":
                return ask(open("*/*"), RESTORE_FROM, null);
            case "folder":
                return ask(new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE), FOLDER, null);
            case "open":
                return fd(Uri.parse(a), b);
            case "delete":
                DocumentsContract.deleteDocument(app.getContentResolver(), Uri.parse(a));
                return "";
            case "hand-over": {
                Uri uri = Files.uri(new File(a));
                boolean share = c.equals("share");
                Intent i = new Intent(share ? Intent.ACTION_SEND : Intent.ACTION_VIEW);
                if (share) {
                    i.setType(b).putExtra(Intent.EXTRA_STREAM, uri);
                } else {
                    i.setDataAndType(uri, b);
                }
                i.setClipData(ClipData.newRawUri("", uri));
                i.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                return ask(Intent.createChooser(i, null), 0, "No app on this phone can open this file.");
            }
            case "notes":
                return ask(open("*/*").putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true), NOTES, null);
            case "save-to":
                return ask(new Intent(Intent.ACTION_CREATE_DOCUMENT)
                        .addCategory(Intent.CATEGORY_OPENABLE)
                        .setType(a.endsWith(".zip") ? "application/zip" : a.endsWith(".pdf") ? "application/pdf" : "application/octet-stream")
                        .putExtra(Intent.EXTRA_TITLE, a), SAVE_TO, null);
            case "import-from":
                return ask(open("*/*"), IMPORT_FROM, null);
            case "send-text":
                return ask(Intent.createChooser(new Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, a), null),
                        0, "No app on this phone can take this text.");
            case "link":
                return ask(new Intent(Intent.ACTION_VIEW, Uri.parse(a)).addCategory(Intent.CATEGORY_BROWSABLE), 0,
                        "No app on this phone can open this address.");
            case "can-unlock":
                return app.getSystemService(KeyguardManager.class).isDeviceSecure() ? "1" : "";
            case "unlock": {
                if (!app.getSystemService(KeyguardManager.class).isDeviceSecure()) {
                    return "!This phone has no PIN, pattern or password itself. Set one in the phone's settings first.";
                }
                MainActivity m = activity.get();
                if (m == null) throw new IllegalStateException("The app is not open.");
                m.runOnUiThread(m::unlock);
                return "";
            }
            case "secure": {
                prefs().edit().putBoolean("secure", a.equals("1")).apply();
                MainActivity m = activity.get();
                if (m != null) m.runOnUiThread(m::secure);
                return "";
            }
            case "picker":
                app.getPackageManager().setComponentEnabledSetting(new ComponentName(app, Library.class),
                        a.equals("1") ? PackageManager.COMPONENT_ENABLED_STATE_ENABLED
                                : PackageManager.COMPONENT_ENABLED_STATE_DISABLED,
                        PackageManager.DONT_KILL_APP);
                return "";
            case "allow-notify": {
                MainActivity m = activity.get();
                if (Build.VERSION.SDK_INT >= 33 && m != null
                        && app.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
                    m.runOnUiThread(() -> m.requestPermissions(new String[] {Manifest.permission.POST_NOTIFICATIONS}, ALLOW));
                }
                return "";
            }
            case "notify":
                tell(a, b, c);
                return "";
            case "widget":
                prefs().edit().putString("widget", a).apply();
                Widget.update(app);
                return "";
            case "refresh-every": {
                int hours = Integer.parseInt(a);
                if (prefs().getInt("refresh", 6) != hours) {
                    prefs().edit().putInt("refresh", hours).apply();
                    app.getSystemService(JobScheduler.class).cancel(JOB_REFRESH);
                    schedule(app.getSystemService(JobScheduler.class));
                }
                return "";
            }
            case "restart": {
                MainActivity m = activity.get();
                if (m == null) throw new IllegalStateException("The app is not open.");
                m.runOnUiThread(() -> {
                    m.startActivity(Intent.makeRestartActivityTask(new ComponentName(app, MainActivity.class)));
                    // the library of the other server needs a new process
                    Runtime.getRuntime().exit(0);
                });
                return "";
            }
            case "schedule":
                schedule(a.equals("1"), b.equals("1"));
                return "";
            case "leave": {
                MainActivity m = activity.get();
                if (m != null) m.runOnUiThread(() -> m.moveTaskToBack(true));
                return "";
            }
            case "feel": {
                MainActivity m = activity.get();
                int what = a.equals("held") ? HapticFeedbackConstants.LONG_PRESS : HapticFeedbackConstants.CLOCK_TICK;
                if (m != null) m.runOnUiThread(() -> m.getWindow().getDecorView().performHapticFeedback(what));
                return "";
            }
            case "folder-set":
                return folder() == null ? "" : "1";
            case "folder-list": {
                JSONArray l = new JSONArray();
                try (Cursor q = children()) {
                    while (q.moveToNext()) l.put(q.getString(1));
                }
                return l.toString();
            }
            case "folder-create": {
                Uri f = DocumentsContract.createDocument(
                        app.getContentResolver(), folderDocument(), "application/octet-stream", a);
                if (f == null) throw new FileNotFoundException("The backup folder cannot be written to.");
                return fd(f, "w");
            }
            case "folder-open":
                return fd(child(a), "r");
            case "folder-delete":
                DocumentsContract.deleteDocument(app.getContentResolver(), child(a));
                return "";
            case "key-public":
                return Base64.encodeToString(publicKey(), Base64.NO_WRAP);
            case "key-sign": {
                PrivateKey k = (PrivateKey) keyStore().getKey(KEY, null);
                if (k == null) throw new IllegalStateException("it is gone");
                Signature s = Signature.getInstance("SHA256withECDSA");
                s.initSign(k);
                s.update(Base64.decode(a, Base64.NO_WRAP));
                return Base64.encodeToString(s.sign(), Base64.NO_WRAP);
            }
            case "key-forget":
                keyStore().deleteEntry(KEY);
                return "";
            case "phone-name":
                return Build.MODEL.startsWith(Build.MANUFACTURER)
                        ? Build.MODEL : Build.MANUFACTURER + " " + Build.MODEL;
            default:
                throw new IllegalArgumentException(op);
        }
    }

    static SharedPreferences prefs() {
        return app.getSharedPreferences("bridge", 0);
    }

    /** Opens the app like the menu of its icon does, with what to do there. */
    static PendingIntent open(Context c, String what) {
        Intent i = new Intent(MainActivity.SHORTCUT + what, null, c, MainActivity.class)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        return PendingIntent.getActivity(c, 0, i, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
    }

    private static void tell(String title, String text, String doc) {
        NotificationManager m = app.getSystemService(NotificationManager.class);
        m.createNotificationChannel(new NotificationChannel(
                "documents", app.getString(R.string.channel), NotificationManager.IMPORTANCE_DEFAULT));
        Notification.Builder n = new Notification.Builder(app, "documents")
                .setSmallIcon(R.drawable.notification)
                .setContentTitle(title)
                .setAutoCancel(true)
                .setVisibility(Notification.VISIBILITY_PRIVATE)
                .setContentIntent(open(app, "doc-" + doc));
        if (!text.isEmpty()) n.setContentText(text);
        // does nothing without the permission
        m.notify(title.startsWith("Due") ? "due" : "new", Integer.parseInt(doc), n.build());
    }

    private static Intent open(String type) {
        return new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType(type);
    }

    private static String ask(Intent i, int code, String none) {
        MainActivity m = activity.get();
        if (m == null) throw new IllegalStateException("The app is not open.");
        m.runOnUiThread(() -> {
            try {
                if (code == 0) m.startActivity(i);
                else m.startActivityForResult(i, code);
            } catch (RuntimeException e) {
                event("problem", none != null ? none : "This phone has no app for choosing files.");
            }
        });
        return "";
    }

    /** The descriptor's owner is the caller from here on. */
    private static String fd(Uri uri, String mode) throws Exception {
        ParcelFileDescriptor p = app.getContentResolver().openFileDescriptor(uri, mode);
        if (p == null) throw new FileNotFoundException("The file cannot be opened.");
        return Integer.toString(p.detachFd());
    }

    private static String network() {
        ConnectivityManager cm = app.getSystemService(ConnectivityManager.class);
        NetworkCapabilities n = cm.getNetworkCapabilities(cm.getActiveNetwork());
        if (n == null) return "";
        return n.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED) ? "free" : "metered";
    }

    // ---- this phone's key, for servers with a port for paired phones ----

    private static final String KEY = "phone";

    private static KeyStore keyStore() throws Exception {
        KeyStore s = KeyStore.getInstance("AndroidKeyStore");
        s.load(null);
        return s;
    }

    /** Makes the key if there is none. It can sign and nothing else, and never leaves the key store. */
    private static synchronized byte[] publicKey() throws Exception {
        Certificate c = keyStore().getCertificate(KEY);
        if (c != null) return c.getPublicKey().getEncoded();
        try {
            return generate(true); // a chip of its own, where there is one
        } catch (ProviderException e) { // there is none, or it fails, as some do
            return generate(false); // the processor's protected part
        }
    }

    private static byte[] generate(boolean strongBox) throws Exception {
        KeyPairGenerator g = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, "AndroidKeyStore");
        g.initialize(new KeyGenParameterSpec.Builder(KEY, KeyProperties.PURPOSE_SIGN)
                .setAlgorithmParameterSpec(new ECGenParameterSpec("secp256r1"))
                .setDigests(KeyProperties.DIGEST_SHA256)
                .setIsStrongBoxBacked(strongBox)
                .build());
        return g.generateKeyPair().getPublic().getEncoded();
    }

    // ---- the folder for scheduled backups ----

    static void setFolder(Uri tree) {
        ContentResolver r = app.getContentResolver();
        int flags = Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION;
        r.takePersistableUriPermission(tree, flags);
        Uri old = folder();
        app.getSharedPreferences("bridge", 0).edit().putString("folder", tree.toString()).apply();
        if (old != null && !old.equals(tree)) {
            try {
                r.releasePersistableUriPermission(old, flags);
            } catch (SecurityException e) {
                // the permission was already gone
            }
        }
    }

    private static Uri folder() {
        String s = app.getSharedPreferences("bridge", 0).getString("folder", null);
        return s == null ? null : Uri.parse(s);
    }

    static Uri folderDocument() throws FileNotFoundException {
        Uri t = folder();
        if (t == null) throw new FileNotFoundException("No folder was chosen for backups.");
        return DocumentsContract.buildDocumentUriUsingTree(t, DocumentsContract.getTreeDocumentId(t));
    }

    private static Cursor children() throws FileNotFoundException {
        Uri t = folder();
        if (t == null) throw new FileNotFoundException("No folder was chosen for backups.");
        Uri list = DocumentsContract.buildChildDocumentsUriUsingTree(t, DocumentsContract.getTreeDocumentId(t));
        Cursor q = app.getContentResolver().query(
                list, new String[] {Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME}, null, null, null);
        if (q == null) throw new FileNotFoundException("The backup folder is not available.");
        return q;
    }

    private static Uri child(String name) throws FileNotFoundException {
        try (Cursor q = children()) {
            while (q.moveToNext()) {
                if (name.equals(q.getString(1))) {
                    return DocumentsContract.buildDocumentUriUsingTree(folder(), q.getString(0));
                }
            }
        }
        throw new FileNotFoundException(name + " is not in the backup folder.");
    }

    // ---- background work ----

    private static void schedule(boolean waiting, boolean backups) {
        JobScheduler s = app.getSystemService(JobScheduler.class);
        // scheduling a job again would stop it if it is running, so only if it is not there
        if (!waiting) {
            s.cancel(JOB_SEND);
        } else if (s.getPendingJob(JOB_SEND) == null) {
            s.schedule(job(JOB_SEND)
                    .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                    .setBackoffCriteria(30_000, JobInfo.BACKOFF_POLICY_EXPONENTIAL)
                    .build());
        }
        schedule(s);
        if (!backups) {
            s.cancel(JOB_BACKUP);
        } else if (s.getPendingJob(JOB_BACKUP) == null) {
            s.schedule(job(JOB_BACKUP).setRequiresBatteryNotLow(true).setPeriodic(6 * HOUR).build());
        }
    }

    private static void schedule(JobScheduler s) {
        int hours = prefs().getInt("refresh", 6);
        if (hours > 0 && s.getPendingJob(JOB_REFRESH) == null) {
            s.schedule(job(JOB_REFRESH)
                    .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                    .setPeriodic(hours * HOUR)
                    .build());
        }
    }

    private static JobInfo.Builder job(int id) {
        // persisted: also after the phone was restarted
        return new JobInfo.Builder(id, new ComponentName(app, SyncJob.class)).setPersisted(true);
    }
}
