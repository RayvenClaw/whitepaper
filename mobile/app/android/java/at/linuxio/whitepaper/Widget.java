package at.linuxio.whitepaper;

import android.appwidget.AppWidgetManager;
import android.appwidget.AppWidgetProvider;
import android.content.ComponentName;
import android.content.Context;
import android.view.View;
import android.widget.RemoteViews;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** Home screen: scan, add and search, what is in the inbox, and the newest documents. */
public final class Widget extends AppWidgetProvider {
    private static final int[] LINES = {R.id.doc1, R.id.doc2, R.id.doc3};

    @Override
    public void onUpdate(Context c, AppWidgetManager m, int[] ids) {
        m.updateAppWidget(ids, views(c));
    }

    static void update(Context c) {
        AppWidgetManager m = AppWidgetManager.getInstance(c);
        // null on devices without a home screen for widgets
        if (m != null) m.updateAppWidget(new ComponentName(c, Widget.class), views(c));
    }

    private static RemoteViews views(Context c) {
        RemoteViews v = new RemoteViews(c.getPackageName(), R.layout.widget);
        v.setOnClickPendingIntent(R.id.scan, Bridge.open(c, "scan"));
        v.setOnClickPendingIntent(R.id.files, Bridge.open(c, "files"));
        v.setOnClickPendingIntent(R.id.search, Bridge.open(c, "search"));
        v.setOnClickPendingIntent(R.id.count, Bridge.open(c, "inbox"));
        // what the app wrote down last; no need to start it for this
        JSONObject d;
        try {
            d = new JSONObject(c.getSharedPreferences("bridge", 0).getString("widget", "{}"));
        } catch (JSONException e) {
            d = new JSONObject();
        }
        int n = d.optInt("inbox");
        v.setTextViewText(R.id.count, n == 0 ? c.getString(R.string.inbox_empty) : c.getString(R.string.inbox_count, n));
        JSONArray docs = d.optJSONArray("docs");
        for (int i = 0; i < LINES.length; i++) {
            JSONObject o = docs == null ? null : docs.optJSONObject(i);
            v.setViewVisibility(LINES[i], o == null ? View.GONE : View.VISIBLE);
            if (o == null) continue;
            v.setTextViewText(LINES[i], o.optString("title"));
            v.setOnClickPendingIntent(LINES[i], Bridge.open(c, "doc-" + o.optInt("id")));
        }
        return v;
    }
}
