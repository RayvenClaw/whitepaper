package at.linuxio.whitepaper;

import android.Manifest;
import android.annotation.SuppressLint;
import android.app.Activity;
import android.content.ClipData;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.res.ColorStateList;
import android.content.res.Configuration;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Insets;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.graphics.ImageFormat;
import android.hardware.camera2.CameraAccessException;
import android.hardware.camera2.CameraCaptureSession;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraDevice;
import android.hardware.camera2.CameraManager;
import android.hardware.camera2.CameraMetadata;
import android.hardware.camera2.CaptureFailure;
import android.hardware.camera2.CaptureRequest;
import android.hardware.camera2.CaptureResult;
import android.hardware.camera2.TotalCaptureResult;
import android.hardware.camera2.params.StreamConfigurationMap;
import android.media.Image;
import android.media.ImageReader;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.SystemClock;
import android.provider.MediaStore;
import android.provider.Settings;
import android.util.Size;
import android.view.Gravity;
import android.view.HapticFeedbackConstants;
import android.view.Surface;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowManager;
import android.widget.Button;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.TextView;
import android.widget.ToggleButton;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.Locale;

/**
 * The scanner. Shows what the camera sees, marks the edges of the page in it, and takes the photo by itself once the
 * page is found for sure and held still. Where the page is and when to take the photo is decided in Rust (live.rs);
 * this class only knows the camera and the screen.
 *
 * <p>The photos are written where the intent says: x.jpg, then x.2.jpg and so on, each with the corners seen in
 * x.jpg.corners. Whether there are any is the answer, so nothing is lost if Android ends the app meanwhile.
 */
public final class ScanActivity extends Activity {
    static final String PATH = "path", WHAT = "what";

    /** What Rust says about a picture; see live::Say. */
    private static final int LOOKING = 0, CLOSER = 1, WHOLE = 2, STILL = 3, SAME = 4, READ = 5;
    /** As in live::SURE and live::LIKELY. */
    private static final float SURE = 0.9f, LIKELY = 0.75f;

    private static final int FOUND = 0xFF4FB5AD, GUESS = 0xFFE0B35A;
    /** Enough for 300 dpi on A4 with some table around it; more only takes longer. */
    private static final int PHOTO_SIDE = 4000;

    private File first;
    private boolean code, single;
    private int taken;

    private LinearLayout root, panel;
    private Stage stage;
    private SurfaceView preview;
    private Marks marks;
    private TextView say;
    private Button leave, instead;
    private Shutter shutter;
    private ToggleButton light, auto;
    /** Until then a message stays that is more important than what is seen. */
    private long keep;

    private HandlerThread cameraThread, lookThread;
    private Handler cameraHandler, lookHandler;
    private String camera;
    private int sensor;
    private boolean front, focuses, asked, resumed;
    private Size photoSize, lookSize, previewSize;
    private CameraDevice device;
    private CameraCaptureSession session;
    private CaptureRequest.Builder watching;
    private volatile ImageReader photos, looks;

    /** Written by the camera's thread, read by the others. */
    private volatile boolean focused, shooting;
    /** Since when a photo is wanted; 0: it is not. By hand: whatever is seen meanwhile. */
    private volatile long wanted;
    private volatile boolean byHand;
    /** The corners a photo that is being taken belongs to. */
    private volatile float[] seen;
    private volatile boolean torch, byItself = true;
    /** Closed as soon as the photo being taken is stored. */
    private volatile boolean leaving;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        Bridge.init(this);
        first = new File(getIntent().getStringExtra(PATH));
        String what = getIntent().getStringExtra(WHAT);
        code = "code".equals(what);
        single = !"pages".equals(what);
        while (!single && file(taken + 1).length() > 0) taken++;
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        if (Bridge.prefs().getBoolean("secure", false)) {
            getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
        }
        byItself = Bridge.prefs().getBoolean("scan-auto", true);
        build();
        Bridge.lookFor(code ? first.getAbsolutePath() : "");
        if (allowed()) prepare();
    }

    private boolean allowed() {
        return checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED;
    }

    @Override
    protected void onResume() {
        super.onResume();
        resumed = true;
        if (allowed()) {
            if (camera == null) prepare();
            open();
        } else if (!asked) {
            asked = true;
            requestPermissions(new String[] {Manifest.permission.CAMERA}, 0);
        } else {
            refused();
        }
    }

    @Override
    protected void onPause() {
        resumed = false;
        close();
        super.onPause();
    }

    @Override
    public void onRequestPermissionsResult(int request, String[] permissions, int[] results) {
        // the answer comes with onResume, which looks again
        if (!allowed() && resumed) refused();
    }

    /** Asking again is possible once; after that only the phone's settings can allow it. */
    private void refused() {
        boolean ask = shouldShowRequestPermissionRationale(Manifest.permission.CAMERA);
        tell("The scanner needs the camera. It is used only while this page is open.");
        offer("Allow the camera", () -> {
            if (ask) {
                requestPermissions(new String[] {Manifest.permission.CAMERA}, 0);
            } else {
                startActivity(new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                        Uri.fromParts("package", getPackageName(), null)));
            }
        });
    }

    // ---- the screen ----

    private void build() {
        root = new LinearLayout(this);
        root.setBackgroundColor(Color.BLACK);
        FrameLayout top = new FrameLayout(this);
        stage = new Stage(this);
        preview = new SurfaceView(this);
        marks = new Marks(this);
        stage.addView(preview);
        stage.addView(marks);
        top.addView(stage, new FrameLayout.LayoutParams(-1, -1));

        say = new TextView(this);
        say.setTextColor(Color.WHITE);
        say.setTextSize(16);
        say.setGravity(Gravity.CENTER);
        say.setPadding(dp(16), dp(10), dp(16), dp(10));
        say.setBackground(rounded(0xB3000000));
        say.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        FrameLayout.LayoutParams p = new FrameLayout.LayoutParams(-2, -2, Gravity.TOP | Gravity.CENTER_HORIZONTAL);
        p.setMargins(dp(16), dp(16), dp(16), 0);
        top.addView(say, p);
        instead = button("");
        instead.setVisibility(View.GONE);
        top.addView(instead, new FrameLayout.LayoutParams(-2, dp(48), Gravity.CENTER));

        panel = new LinearLayout(this);
        panel.setGravity(Gravity.CENTER);
        leave = button("");
        leave.setOnClickListener(v -> done());
        shutter = new Shutter(this);
        shutter.setContentDescription("Take the photo");
        shutter.setOnClickListener(v -> {
            byHand = true;
            want();
        });
        light = toggle("Light");
        light.setEnabled(false);
        light.setOnCheckedChangeListener((b, on) -> {
            torch = on;
            watch();
        });
        auto = toggle("Auto");
        auto.setContentDescription("Take the photo automatically");
        auto.setChecked(byItself);
        auto.setOnCheckedChangeListener((b, on) -> {
            byItself = on;
            Bridge.prefs().edit().putBoolean("scan-auto", on).apply();
        });
        // a code is read as soon as it can be, there is nothing to choose
        if (code) auto.setVisibility(View.INVISIBLE);
        for (View v : new View[] {leave, shutter, group(light, auto)}) {
            LinearLayout slot = new LinearLayout(this);
            slot.setGravity(Gravity.CENTER);
            slot.addView(v);
            panel.addView(slot);
        }
        root.addView(top);
        root.addView(panel);
        arrange();
        count();
        tell(code ? "Point the camera at the QR code" : "Point the camera at the page");
        if (Build.VERSION.SDK_INT >= 30) {
            getWindow().setDecorFitsSystemWindows(false);
            root.setOnApplyWindowInsetsListener((v, i) -> {
                Insets s = i.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
                v.setPadding(s.left, s.top, s.right, s.bottom);
                return WindowInsets.CONSUMED;
            });
        }
        setContentView(root);
        if (Build.VERSION.SDK_INT >= 30) {
            // white signs on black, also while the phone is set to light
            getWindow().getInsetsController().setSystemBarsAppearance(0,
                    android.view.WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS
                            | android.view.WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS);
        }
        preview.getHolder().addCallback(new SurfaceHolder.Callback() {
            @Override
            public void surfaceCreated(SurfaceHolder h) {}

            @Override
            public void surfaceChanged(SurfaceHolder h, int format, int w, int hh) {
                open();
            }

            @Override
            public void surfaceDestroyed(SurfaceHolder h) {
                close();
            }
        });
    }

    /** The buttons below the picture, or beside it when the phone is held across. */
    private void arrange() {
        Configuration c = getResources().getConfiguration();
        boolean wide = c.orientation == Configuration.ORIENTATION_LANDSCAPE;
        root.setOrientation(wide ? LinearLayout.HORIZONTAL : LinearLayout.VERTICAL);
        panel.setOrientation(wide ? LinearLayout.VERTICAL : LinearLayout.HORIZONTAL);
        root.getChildAt(0).setLayoutParams(new LinearLayout.LayoutParams(wide ? 0 : -1, wide ? -1 : 0, 1));
        panel.setLayoutParams(new LinearLayout.LayoutParams(wide ? dp(132) : -1, wide ? -1 : dp(132)));
        for (int i = 0; i < panel.getChildCount(); i++) {
            panel.getChildAt(i).setLayoutParams(new LinearLayout.LayoutParams(wide ? -1 : 0, wide ? 0 : -1, 1));
        }
        shape();
    }

    @Override
    public void onConfigurationChanged(Configuration c) {
        super.onConfigurationChanged(c);
        arrange();
    }

    /** The picture has the sides of the camera's, turned as the phone is held. */
    private void shape() {
        if (lookSize == null) return;
        float a = (float) lookSize.getWidth() / lookSize.getHeight();
        stage.aspect = turn() % 180 == 0 ? a : 1 / a;
        stage.requestLayout();
    }

    private int dp(float v) {
        return Math.round(v * getResources().getDisplayMetrics().density);
    }

    private GradientDrawable rounded(int color) {
        GradientDrawable d = new GradientDrawable();
        d.setColor(color);
        d.setCornerRadius(dp(24));
        return d;
    }

    private <T extends Button> T dress(T b) {
        b.setAllCaps(false);
        b.setTextSize(15);
        b.setMinWidth(dp(88));
        b.setMinimumWidth(dp(88));
        b.setMinHeight(dp(48));
        b.setMinimumHeight(dp(48));
        b.setPadding(dp(14), 0, dp(14), 0);
        b.setStateListAnimator(null);
        return b;
    }

    private Button button(String text) {
        Button b = dress(new Button(this));
        b.setText(text);
        b.setTextColor(Color.WHITE);
        b.setBackground(new RippleDrawable(ColorStateList.valueOf(0x55FFFFFF), rounded(0xFF333A39), null));
        return b;
    }

    private ToggleButton toggle(String text) {
        ToggleButton b = dress(new ToggleButton(this));
        b.setTextOn(text);
        b.setTextOff(text);
        b.setText(text);
        int[][] states = {{-android.R.attr.state_enabled}, {android.R.attr.state_checked}, {}};
        GradientDrawable d = new GradientDrawable();
        d.setCornerRadius(dp(24));
        d.setColor(new ColorStateList(states, new int[] {0xFF1D2221, FOUND, 0xFF333A39}));
        b.setTextColor(new ColorStateList(states, new int[] {0xFF8A9492, 0xFF0A1413, Color.WHITE}));
        b.setBackground(new RippleDrawable(ColorStateList.valueOf(0x55FFFFFF), d, null));
        return b;
    }

    private LinearLayout group(View... l) {
        LinearLayout g = new LinearLayout(this);
        g.setOrientation(LinearLayout.VERTICAL);
        for (View v : l) {
            LinearLayout.LayoutParams p = new LinearLayout.LayoutParams(-2, -2);
            p.setMargins(0, dp(4), 0, dp(4));
            g.addView(v, p);
        }
        return g;
    }

    private void tell(String text) {
        // the same again would be read out again
        if (!text.contentEquals(say.getText())) say.setText(text);
    }

    private void offer(String text, Runnable what) {
        instead.setText(text);
        instead.setOnClickListener(v -> {
            instead.setVisibility(View.GONE);
            what.run();
        });
        instead.setVisibility(View.VISIBLE);
    }

    private void count() {
        leave.setText(taken == 0 ? "Cancel" : "Done (" + taken + ")");
        leave.setContentDescription(taken == 0 ? "Cancel"
                : taken == 1 ? "Done, 1 page" : "Done, " + taken + " pages");
    }

    /** What Rust found in a picture. */
    private void show(float[] r) {
        if (!resumed) return;
        int what = (int) r[0];
        boolean sure = r[1] >= SURE;
        float[] q = r.length == 12 ? Arrays.copyOfRange(r, 4, 12) : null;
        // a mere guess would dance about
        marks.show(r[1] >= 0.5f || what != LOOKING ? q : null, sure, front);
        shutter.held(byItself ? r[2] : 0);
        if (SystemClock.uptimeMillis() < keep || shooting) return;
        if (code) {
            tell("Point the camera at the QR code");
        } else if (what == CLOSER) {
            tell("Go closer to the page");
        } else if (what == WHOLE) {
            tell("Get the whole page into the picture");
        } else if (what == SAME && byItself) {
            tell("This page is taken. Go on to the next one, or tap to take it again");
        } else if (what == LOOKING) {
            tell("Point the camera at the page");
        } else if (!sure) {
            tell("Is this the page? Tap to take it");
        } else {
            tell(byItself ? "Hold still…" : "Page found. Tap to take it");
        }
    }

    private void done() {
        if (shooting && !leaving && resumed) {
            // the photo being taken still belongs to it
            leaving = true;
            root.postDelayed(this::done, 3000);
            return;
        }
        if (isFinishing()) return;
        setResult(taken > 0 ? RESULT_OK : RESULT_CANCELED);
        finish();
    }

    /** Nothing that was taken is lost by going back. */
    @Override
    @SuppressWarnings("deprecation")
    public void onBackPressed() {
        done();
    }

    // ---- the camera ----

    private void problem(String text) {
        runOnUiThread(() -> {
            if (isFinishing()) return;
            keep = Long.MAX_VALUE;
            tell(text);
            offer("Use the camera app", () -> {
                Uri uri = Files.uri(file(taken + 1));
                Intent i = new Intent(MediaStore.ACTION_IMAGE_CAPTURE).putExtra(MediaStore.EXTRA_OUTPUT, uri);
                i.setClipData(ClipData.newRawUri("", uri));
                i.addFlags(Intent.FLAG_GRANT_WRITE_URI_PERMISSION | Intent.FLAG_GRANT_READ_URI_PERMISSION);
                try {
                    startActivityForResult(i, Bridge.PHOTO);
                } catch (RuntimeException e) {
                    tell("There is no camera app on this phone.");
                }
            });
        });
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (file(taken + 1).length() > 0) taken++;
        done();
    }

    /** Which camera, and how large its pictures are. */
    private void prepare() {
        CameraManager m = getSystemService(CameraManager.class);
        try {
            CameraCharacteristics best = null;
            for (String id : m.getCameraIdList()) {
                CameraCharacteristics c = m.getCameraCharacteristics(id);
                Integer facing = c.get(CameraCharacteristics.LENS_FACING);
                boolean back = facing != null && facing == CameraMetadata.LENS_FACING_BACK;
                if (best == null || (front && back)) {
                    camera = id;
                    best = c;
                    front = facing != null && facing == CameraMetadata.LENS_FACING_FRONT;
                }
            }
            StreamConfigurationMap map =
                    best == null ? null : best.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP);
            if (map == null) {
                camera = null;
                problem("The scanner cannot use a camera on this phone.");
                return;
            }
            Integer s = best.get(CameraCharacteristics.SENSOR_ORIENTATION);
            sensor = s == null ? 90 : s;
            int[] af = best.get(CameraCharacteristics.CONTROL_AF_AVAILABLE_MODES);
            focuses = af != null
                    && Arrays.stream(af).anyMatch(a -> a == CameraMetadata.CONTROL_AF_MODE_CONTINUOUS_PICTURE);
            light.setEnabled(Boolean.TRUE.equals(best.get(CameraCharacteristics.FLASH_INFO_AVAILABLE)));
            photoSize = choose(map.getOutputSizes(ImageFormat.JPEG), 0, PHOTO_SIDE);
            // of the same shape, so that the same place is at the same share of the picture
            float shape = (float) photoSize.getWidth() / photoSize.getHeight();
            lookSize = choose(map.getOutputSizes(ImageFormat.YUV_420_888), shape, code ? 1280 : 800);
            previewSize = choose(map.getOutputSizes(SurfaceHolder.class), shape, 1280);
        } catch (CameraAccessException | RuntimeException e) {
            camera = null;
            problem("The camera does not answer.");
            return;
        }
        shape();
        preview.getHolder().setFixedSize(previewSize.getWidth(), previewSize.getHeight());
    }

    /**
     * The smallest size whose longer side is at least {@code side}, else the largest; of the shape if there is one,
     * else 4:3, as sensors are: then nothing is cut off.
     */
    private static Size choose(Size[] all, float shape, int side) {
        float wish = shape == 0 ? 4 / 3f : shape;
        Size best = null;
        for (int strict = 1; strict >= 0 && best == null; strict--) {
            for (Size s : all) {
                float a = (float) s.getWidth() / s.getHeight();
                if (strict == 1 && Math.abs(a - wish) > 0.02f) continue;
                if (best == null) best = s;
                boolean enough = s.getWidth() >= side, had = best.getWidth() >= side;
                boolean smaller = s.getWidth() < best.getWidth();
                if (enough ? !had || smaller : !had && !smaller) best = s;
            }
        }
        if (best == null) throw new IllegalStateException();
        return best;
    }

    /** How far the sensor's picture has to be turned clockwise to stand upright, in degrees. */
    @SuppressWarnings("deprecation")
    private int turn() {
        int held;
        switch (getWindowManager().getDefaultDisplay().getRotation()) {
            case Surface.ROTATION_90:
                held = 90;
                break;
            case Surface.ROTATION_180:
                held = 180;
                break;
            case Surface.ROTATION_270:
                held = 270;
                break;
            default:
                held = 0;
        }
        return (front ? sensor + held : sensor - held + 360) % 360;
    }

    /** Called whenever something it needs is there; begins once everything is. */
    @SuppressLint("MissingPermission")
    private void open() {
        Surface s = preview.getHolder().getSurface();
        android.graphics.Rect r = preview.getHolder().getSurfaceFrame();
        if (!resumed || camera == null || cameraThread != null || s == null || !s.isValid() || !allowed()) return;
        // the size asked for comes a moment after the surface
        if (r.width() != previewSize.getWidth() || r.height() != previewSize.getHeight()) return;
        instead.setVisibility(View.GONE);
        keep = 0;
        shooting = byHand = false;
        wanted = 0;
        cameraThread = new HandlerThread("camera");
        cameraThread.start();
        cameraHandler = new Handler(cameraThread.getLooper());
        lookThread = new HandlerThread("look");
        lookThread.start();
        lookHandler = new Handler(lookThread.getLooper());
        looks = ImageReader.newInstance(lookSize.getWidth(), lookSize.getHeight(), ImageFormat.YUV_420_888, 2);
        looks.setOnImageAvailableListener(this::look, lookHandler);
        photos = ImageReader.newInstance(photoSize.getWidth(), photoSize.getHeight(), ImageFormat.JPEG, 2);
        photos.setOnImageAvailableListener(this::store, cameraHandler);
        ImageReader l = looks, p = photos;
        try {
            getSystemService(CameraManager.class).openCamera(camera, new CameraDevice.StateCallback() {
                @Override
                public void onOpened(CameraDevice d) {
                    runOnUiThread(() -> {
                        // closed again meanwhile
                        if (l != looks) d.close();
                        else begin(d, s, l, p);
                    });
                }

                @Override
                public void onDisconnected(CameraDevice d) {
                    d.close();
                    runOnUiThread(() -> {
                        if (d == device) problem("Another app is using the camera.");
                    });
                }

                @Override
                public void onError(CameraDevice d, int error) {
                    d.close();
                    problem("The camera does not work at the moment.");
                }
            }, cameraHandler);
        } catch (CameraAccessException | RuntimeException e) {
            problem("The camera cannot be used at the moment.");
        }
    }

    @SuppressWarnings("deprecation")
    private void begin(CameraDevice d, Surface s, ImageReader l, ImageReader p) {
        device = d;
        try {
            watching = d.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW);
            watching.addTarget(s);
            watching.addTarget(l.getSurface());
            d.createCaptureSession(Arrays.asList(s, l.getSurface(), p.getSurface()),
                    new CameraCaptureSession.StateCallback() {
                        @Override
                        public void onConfigured(CameraCaptureSession c) {
                            runOnUiThread(() -> {
                                if (d != device) return;
                                session = c;
                                watch();
                            });
                        }

                        @Override
                        public void onConfigureFailed(CameraCaptureSession c) {
                            problem("The camera does not work the way the scanner needs it.");
                        }
                    }, cameraHandler);
        } catch (CameraAccessException | RuntimeException e) {
            problem("The camera cannot be used at the moment.");
        }
    }

    private void set(CaptureRequest.Builder b) {
        if (focuses) {
            b.set(CaptureRequest.CONTROL_AF_MODE, CameraMetadata.CONTROL_AF_MODE_CONTINUOUS_PICTURE);
        }
        // never the flash: it would shine back from the paper. The light stays on and can be seen before.
        b.set(CaptureRequest.CONTROL_AE_MODE, CameraMetadata.CONTROL_AE_MODE_ON);
        b.set(CaptureRequest.FLASH_MODE, torch ? CameraMetadata.FLASH_MODE_TORCH : CameraMetadata.FLASH_MODE_OFF);
    }

    /** Pictures all the time, for the screen and for finding the page. */
    private void watch() {
        if (session == null) return;
        set(watching);
        try {
            session.setRepeatingRequest(watching.build(), new CameraCaptureSession.CaptureCallback() {
                @Override
                public void onCaptureCompleted(CameraCaptureSession s, CaptureRequest r, TotalCaptureResult t) {
                    Integer af = t.get(CaptureResult.CONTROL_AF_STATE);
                    focused = !focuses || af == null || af == CameraMetadata.CONTROL_AF_STATE_PASSIVE_FOCUSED
                            || af == CameraMetadata.CONTROL_AF_STATE_FOCUSED_LOCKED;
                    long since = wanted;
                    // a camera that cannot focus here takes the photo all the same
                    if (since != 0 && !shooting && (focused || SystemClock.uptimeMillis() - since > 1000)) {
                        wanted = 0;
                        shoot(s);
                    }
                }
            }, cameraHandler);
        } catch (CameraAccessException | RuntimeException e) {
            // it is being closed
        }
    }

    private void want() {
        if (session != null && !shooting && wanted == 0) wanted = SystemClock.uptimeMillis();
    }

    /** On the camera's thread. */
    private void shoot(CameraCaptureSession s) {
        shooting = true;
        byHand = false;
        ImageReader into = photos;
        if (into == null) return;
        Surface target = into.getSurface();
        try {
            CaptureRequest.Builder b = s.getDevice().createCaptureRequest(CameraDevice.TEMPLATE_STILL_CAPTURE);
            b.addTarget(target);
            set(b);
            b.set(CaptureRequest.JPEG_ORIENTATION, turn());
            b.set(CaptureRequest.JPEG_QUALITY, (byte) 93);
            s.capture(b.build(), new CameraCaptureSession.CaptureCallback() {
                @Override
                public void onCaptureFailed(CameraCaptureSession s, CaptureRequest r, CaptureFailure f) {
                    missed();
                }
            }, cameraHandler);
        } catch (CameraAccessException | RuntimeException e) {
            missed();
        }
    }

    private void missed() {
        shooting = false;
        runOnUiThread(() -> {
            if (leaving) {
                done();
                return;
            }
            keep = SystemClock.uptimeMillis() + 2000;
            tell("The photo did not work. Try again.");
        });
    }

    private File file(int n) {
        String p = first.getPath();
        return n == 1 ? first : new File(p.substring(0, p.length() - ".jpg".length()) + "." + n + ".jpg");
    }

    /** On the thread for looking: the next picture is fetched when this one is done with. */
    private void look(ImageReader reader) {
        float[] r;
        try (Image i = reader.acquireLatestImage()) {
            if (i == null || shooting) return;
            Image.Plane[] p = i.getPlanes();
            r = Bridge.look(p[0].getBuffer(), p[0].getRowStride(), p[1].getBuffer(), p[2].getBuffer(), p[1].getRowStride(),
                    p[1].getPixelStride(), i.getWidth(), i.getHeight(), turn() / 90, SystemClock.elapsedRealtime());
        } catch (IllegalStateException e) {
            return; // closed meanwhile
        }
        if (r == null || r.length < 4) return;
        if (r[0] == READ) {
            taken = 1;
            shooting = true; // nothing more is looked at
            runOnUiThread(() -> {
                root.performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY);
                leaving = true;
                done();
            });
            return;
        }
        seen = r.length == 12 && r[1] >= LIKELY ? Arrays.copyOfRange(r, 4, 12) : null;
        if (r[3] > 0 && byItself) want();
        else if (!byHand) wanted = 0; // moved before the camera was ready
        runOnUiThread(() -> show(r));
    }

    /** On the camera's thread: the photo is there. */
    private void store(ImageReader reader) {
        float[] q = seen;
        File to = file(taken + 1);
        try (Image i = reader.acquireNextImage()) {
            if (i == null) return;
            ByteBuffer b = i.getPlanes()[0].getBuffer();
            byte[] jpeg = new byte[b.remaining()];
            b.get(jpeg);
            File corners = new File(to.getPath() + ".corners");
            if (q != null && !code) {
                write(corners, String.format(Locale.ROOT, "[[%f,%f],[%f,%f],[%f,%f],[%f,%f]]",
                        q[0], q[1], q[2], q[3], q[4], q[5], q[6], q[7]).getBytes(StandardCharsets.UTF_8));
            } else {
                corners.delete();
            }
            // only complete photos have the name that is looked for
            File part = new File(to.getPath() + ".part");
            write(part, jpeg);
            if (!part.renameTo(to)) throw new IOException();
        } catch (IOException | RuntimeException e) {
            shooting = leaving = false;
            runOnUiThread(() -> {
                keep = SystemClock.uptimeMillis() + 4000;
                tell("The photo could not be stored. Is the phone full?");
            });
            return;
        }
        Bridge.taken();
        runOnUiThread(() -> {
            taken++;
            root.performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY);
            if (single || leaving) {
                shooting = false;
                done();
                return;
            }
            marks.blink();
            count();
            keep = SystemClock.uptimeMillis() + 1500;
            tell("Page " + taken + " taken. Go on to the next one");
            shooting = false;
        });
    }

    private static void write(File to, byte[] b) throws IOException {
        try (FileOutputStream out = new FileOutputStream(to)) {
            out.write(b);
            out.getFD().sync();
        }
    }

    private void close() {
        if (cameraThread == null) return;
        session = null;
        if (device != null) device.close();
        device = null;
        // on their own threads, after what is being done there: Rust may just be reading a picture
        ImageReader l = looks, p = photos;
        looks = photos = null;
        lookHandler.post(l::close);
        cameraHandler.post(p::close);
        cameraThread.quitSafely();
        lookThread.quitSafely();
        cameraThread = lookThread = null;
        marks.show(null, false, false);
    }

    // ---- views ----

    /** Gives what is in it the shape of the camera's picture, as large as fits. */
    private static final class Stage extends FrameLayout {
        float aspect = 3 / 4f;

        Stage(Context c) {
            super(c);
        }

        @Override
        protected void onMeasure(int w, int h) {
            int width = MeasureSpec.getSize(w), height = MeasureSpec.getSize(h);
            setMeasuredDimension(width, height);
            int iw = Math.min(width, Math.round(height * aspect)), ih = Math.min(height, Math.round(width / aspect));
            for (int i = 0; i < getChildCount(); i++) {
                getChildAt(i).measure(MeasureSpec.makeMeasureSpec(iw, MeasureSpec.EXACTLY),
                        MeasureSpec.makeMeasureSpec(ih, MeasureSpec.EXACTLY));
            }
        }

        @Override
        protected void onLayout(boolean changed, int l, int t, int r, int b) {
            for (int i = 0; i < getChildCount(); i++) {
                View v = getChildAt(i);
                int x = (r - l - v.getMeasuredWidth()) / 2, y = (b - t - v.getMeasuredHeight()) / 2;
                v.layout(x, y, x + v.getMeasuredWidth(), y + v.getMeasuredHeight());
            }
        }
    }

    /** The edges of the page, drawn over the camera's picture. */
    private final class Marks extends View {
        private final Paint line = new Paint(Paint.ANTI_ALIAS_FLAG), fill = new Paint(), flash = new Paint();
        private final Path path = new Path();
        private float[] at, to;
        private long blink;

        Marks(Context c) {
            super(c);
            line.setStyle(Paint.Style.STROKE);
            line.setStrokeWidth(dp(3));
            line.setStrokeJoin(Paint.Join.ROUND);
            flash.setColor(Color.WHITE);
            setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
        }

        void show(float[] q, boolean sure, boolean mirrored) {
            if (q != null && mirrored) for (int i = 0; i < 8; i += 2) q[i] = 1 - q[i];
            to = q;
            // follows smoothly, but another page is marked at once where it is
            boolean near = q != null && at != null;
            for (int i = 0; near && i < 8; i++) near = Math.abs(q[i] - at[i]) < 0.1f;
            if (!near) at = q == null ? null : q.clone();
            line.setColor(sure ? FOUND : GUESS);
            fill.setColor((sure ? FOUND : GUESS) & 0x33FFFFFF);
            invalidate();
        }

        void blink() {
            blink = SystemClock.uptimeMillis();
            invalidate();
        }

        @Override
        protected void onDraw(Canvas c) {
            long since = SystemClock.uptimeMillis() - blink;
            if (since < 250) {
                flash.setAlpha((int) (200 * (250 - since) / 250));
                c.drawRect(0, 0, getWidth(), getHeight(), flash);
                postInvalidateOnAnimation();
            }
            if (at == null || to == null) return;
            float rest = 0;
            path.rewind();
            for (int i = 0; i < 8; i++) {
                at[i] += (to[i] - at[i]) * 0.35f;
                rest = Math.max(rest, Math.abs(to[i] - at[i]));
            }
            for (int i = 0; i < 8; i += 2) {
                float x = at[i] * getWidth(), y = at[i + 1] * getHeight();
                if (i == 0) path.moveTo(x, y);
                else path.lineTo(x, y);
            }
            path.close();
            c.drawPath(path, fill);
            c.drawPath(path, line);
            if (rest > 0.001f) postInvalidateOnAnimation();
        }
    }

    /** The button for the photo; the ring around it fills while the page is held still. */
    private final class Shutter extends View {
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private float held;

        Shutter(Context c) {
            super(c);
            setClickable(true);
            setFocusable(true);
        }

        void held(float v) {
            if (v == held) return;
            held = v;
            invalidate();
        }

        @Override
        public CharSequence getAccessibilityClassName() {
            return Button.class.getName();
        }

        @Override
        protected void onMeasure(int w, int h) {
            setMeasuredDimension(dp(84), dp(84));
        }

        @Override
        protected void drawableStateChanged() {
            super.drawableStateChanged();
            invalidate();
        }

        @Override
        protected void onDraw(Canvas c) {
            float m = getWidth() / 2f, r = m - dp(5);
            paint.setStyle(Paint.Style.STROKE);
            paint.setStrokeWidth(dp(4));
            paint.setColor(isFocused() ? FOUND : 0xFF8A9492);
            c.drawCircle(m, m, r, paint);
            if (held > 0) {
                paint.setColor(FOUND);
                paint.setStrokeWidth(dp(6));
                c.drawArc(m - r, m - r, m + r, m + r, -90, 360 * held, false, paint);
            }
            paint.setStyle(Paint.Style.FILL);
            paint.setColor(isPressed() ? 0xFFB5BDBB : Color.WHITE);
            c.drawCircle(m, m, r - dp(7), paint);
        }
    }
}
