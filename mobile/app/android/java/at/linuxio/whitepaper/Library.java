package at.linuxio.whitepaper;

import android.content.res.AssetFileDescriptor;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.graphics.Point;
import android.os.CancellationSignal;
import android.os.ParcelFileDescriptor;
import android.provider.DocumentsContract.Document;
import android.provider.DocumentsContract.Root;
import android.provider.DocumentsProvider;
import java.io.File;
import java.io.FileNotFoundException;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * The documents on this phone in the system's file picker, to be read only. Switched off until the user
 * wants it; only the system may ask, and other apps get just the file that was chosen.
 */
public final class Library extends DocumentsProvider {
    static final String AUTHORITY = "at.linuxio.whitepaper.documents";
    private static final String TOP = "all";
    private static final String[] ROOT = {
        Root.COLUMN_ROOT_ID, Root.COLUMN_DOCUMENT_ID, Root.COLUMN_TITLE, Root.COLUMN_ICON, Root.COLUMN_FLAGS
    };
    private static final String[] DOCUMENT = {
        Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE,
        Document.COLUMN_SIZE, Document.COLUMN_LAST_MODIFIED, Document.COLUMN_FLAGS
    };

    @Override
    public boolean onCreate() {
        return true;
    }

    private JSONArray library(String words) throws FileNotFoundException {
        Bridge.init(getContext());
        try {
            return new JSONArray(Bridge.library(words));
        } catch (JSONException e) {
            throw new FileNotFoundException("The library cannot be read.");
        }
    }

    private JSONObject one(String id) throws FileNotFoundException {
        JSONArray l = library("");
        for (int i = 0; i < l.length(); i++) {
            JSONObject o = l.optJSONObject(i);
            if (id.equals(o.optString("id"))) return o;
        }
        throw new FileNotFoundException();
    }

    /** Fills what was asked for, in the order it was asked for. */
    private static void row(MatrixCursor m, Object... values) {
        MatrixCursor.RowBuilder r = m.newRow();
        for (int i = 0; i < values.length; i += 2) r.add((String) values[i], values[i + 1]);
    }

    private static void document(MatrixCursor m, JSONObject o) {
        row(m, Document.COLUMN_DOCUMENT_ID, o.optString("id"), Document.COLUMN_DISPLAY_NAME, o.optString("name"),
                Document.COLUMN_MIME_TYPE, o.optString("mime"), Document.COLUMN_SIZE, o.optLong("size"),
                Document.COLUMN_LAST_MODIFIED, o.optLong("time"), Document.COLUMN_FLAGS,
                o.optString("thumb").isEmpty() ? 0 : Document.FLAG_SUPPORTS_THUMBNAIL);
    }

    @Override
    public Cursor queryRoots(String[] columns) {
        MatrixCursor m = new MatrixCursor(columns != null ? columns : ROOT);
        row(m, Root.COLUMN_ROOT_ID, TOP, Root.COLUMN_DOCUMENT_ID, TOP,
                Root.COLUMN_TITLE, getContext().getString(R.string.app), Root.COLUMN_ICON, R.mipmap.icon,
                Root.COLUMN_FLAGS, Root.FLAG_LOCAL_ONLY | Root.FLAG_SUPPORTS_SEARCH);
        return m;
    }

    @Override
    public Cursor queryDocument(String id, String[] columns) throws FileNotFoundException {
        MatrixCursor m = new MatrixCursor(columns != null ? columns : DOCUMENT);
        if (id.equals(TOP)) {
            row(m, Document.COLUMN_DOCUMENT_ID, TOP, Document.COLUMN_DISPLAY_NAME, getContext().getString(R.string.app),
                    Document.COLUMN_MIME_TYPE, Document.MIME_TYPE_DIR, Document.COLUMN_FLAGS, 0);
        } else {
            document(m, one(id));
        }
        return m;
    }

    private Cursor list(String words, String[] columns) throws FileNotFoundException {
        MatrixCursor m = new MatrixCursor(columns != null ? columns : DOCUMENT);
        JSONArray l = library(words);
        for (int i = 0; i < l.length(); i++) document(m, l.optJSONObject(i));
        return m;
    }

    @Override
    public Cursor queryChildDocuments(String parent, String[] columns, String order) throws FileNotFoundException {
        return list("", columns);
    }

    @Override
    public Cursor querySearchDocuments(String root, String words, String[] columns) throws FileNotFoundException {
        return list(words, columns);
    }

    private static ParcelFileDescriptor read(String path) throws FileNotFoundException {
        return ParcelFileDescriptor.open(new File(path), ParcelFileDescriptor.MODE_READ_ONLY);
    }

    @Override
    public ParcelFileDescriptor openDocument(String id, String mode, CancellationSignal s) throws FileNotFoundException {
        if (!mode.equals("r")) throw new FileNotFoundException("Documents can only be read.");
        return read(one(id).optString("path"));
    }

    @Override
    public AssetFileDescriptor openDocumentThumbnail(String id, Point size, CancellationSignal s)
            throws FileNotFoundException {
        String path = one(id).optString("thumb");
        if (path.isEmpty()) throw new FileNotFoundException();
        return new AssetFileDescriptor(read(path), 0, AssetFileDescriptor.UNKNOWN_LENGTH);
    }
}
