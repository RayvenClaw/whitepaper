package at.linuxio.whitepaper;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;
import android.webkit.MimeTypeMap;
import java.io.File;
import java.io.FileNotFoundException;
import java.util.List;
import java.util.Locale;

/**
 * Lets another app read the one file handed to it, or the camera write the one photo asked for.
 * Not exported: access exists only through the permission that comes with our own intents.
 */
public final class Files extends ContentProvider {
    static final String AUTHORITY = "at.linuxio.whitepaper.files";

    static Uri uri(File f) {
        Uri.Builder b = new Uri.Builder().scheme("content").authority(AUTHORITY);
        // …/instances/3/share/name: the library of another server than the first
        File library = f.getParentFile().getParentFile();
        if (library.getParentFile().getName().equals("instances")) b.appendPath(library.getName());
        return b.appendPath(f.getParentFile().getName()).appendPath(f.getName()).build();
    }

    private File file(Uri u) throws FileNotFoundException {
        List<String> p = u.getPathSegments();
        File base = getContext().getFilesDir();
        if (p.size() == 3 && p.get(0).matches("[0-9]{1,9}")) {
            base = new File(new File(base, "instances"), p.get(0));
            p = p.subList(1, 3);
        }
        if (p.size() == 2) {
            String dir = p.get(0), name = p.get(1);
            boolean known = dir.equals("share") || (dir.equals("scan") && name.startsWith("capture-") && name.endsWith(".jpg"));
            if (known && !name.contains("/") && !name.equals("..")) {
                return new File(new File(base, dir), name);
            }
        }
        throw new FileNotFoundException();
    }

    @Override
    public ParcelFileDescriptor openFile(Uri u, String mode) throws FileNotFoundException {
        File f = file(u);
        boolean photo = f.getParentFile().getName().equals("scan");
        return ParcelFileDescriptor.open(f, photo
                ? ParcelFileDescriptor.parseMode(mode)
                : ParcelFileDescriptor.MODE_READ_ONLY);
    }

    @Override
    public Cursor query(Uri u, String[] columns, String s, String[] args, String order) {
        try {
            File f = file(u);
            String[] c = columns != null ? columns : new String[] {OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE};
            Object[] row = new Object[c.length];
            for (int i = 0; i < c.length; i++) {
                if (c[i].equals(OpenableColumns.DISPLAY_NAME)) row[i] = f.getName();
                else if (c[i].equals(OpenableColumns.SIZE)) row[i] = f.length();
            }
            MatrixCursor m = new MatrixCursor(c, 1);
            m.addRow(row);
            return m;
        } catch (FileNotFoundException e) {
            return null;
        }
    }

    @Override
    public String getType(Uri u) {
        String name = u.getLastPathSegment();
        int dot = name == null ? -1 : name.lastIndexOf('.');
        String t = dot < 0 ? null
                : MimeTypeMap.getSingleton().getMimeTypeFromExtension(name.substring(dot + 1).toLowerCase(Locale.ROOT));
        return t != null ? t : "application/octet-stream";
    }

    @Override
    public boolean onCreate() {
        return true;
    }

    @Override
    public Uri insert(Uri u, ContentValues v) {
        throw new UnsupportedOperationException();
    }

    @Override
    public int delete(Uri u, String s, String[] a) {
        throw new UnsupportedOperationException();
    }

    @Override
    public int update(Uri u, ContentValues v, String s, String[] a) {
        throw new UnsupportedOperationException();
    }
}
