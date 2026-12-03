package io.noscreen.receiver;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.ActivityInfo;
import android.content.res.Configuration;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.os.Build;
import android.os.Bundle;
import android.os.SystemClock;
import android.text.InputType;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import android.view.inputmethod.InputMethodManager;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;

public final class MainActivity extends Activity {
    private static final int BACKGROUND = 0xff10121b;
    private static final int ACCENT = 0xffa8bdff;
    private static final int INK = 0xff151e38;
    private static final int TEXT = 0xfff5f6fc;
    private static final int MUTED = 0xffadb3c9;
    private static final int PANEL = 0xff1b2030;
    private static final int BUTTON = 0xff272d40;

    private static final String AUTO = "auto_connect";
    private static final String ORIENTATION = "orientation";
    private static final String PRESENTATION = "presentation";
    private static final String TOUCH = "touch";
    private static final String TOUCHPAD = "touchpad";
    private static final String POINTER_SPEED = "pointer_speed";
    private static final String MOUSE = "mouse";
    private static final String KEYBOARD = "keyboard";
    private static final String SETTINGS_GESTURE = "settings_gesture";
    private static final int[] LEAD_MS = { 0, 8, 16 };
    private static final int DEFAULT_LEAD_OPTION = 1;
    private static final int[] SETTINGS_FINGERS = { 3, 4, 0 };
    private static final float[] POINTER_GAIN = { 0.65f, 1f, 1.55f };

    private SharedPreferences settings;
    private PairedHosts pairedHosts;
    private HostDiscovery discovery;
    private Session session;
    private LinearLayout hostList;
    private TextView setupStatus;
    private EditText linkField;
    private AlertDialog settingsDialog;
    private AlertDialog choiceDialog;
    private AlertDialog tipsDialog;
    private boolean foreground;
    private boolean suppressAutoConnect;
    private String attemptedEndpoint = "";
    private String lastLink = "";
    private long attemptedAt;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        settings = getSharedPreferences("settings", MODE_PRIVATE);
        pairedHosts = new PairedHosts(this);
        discovery = new HostDiscovery(this, this::onHostsChanged);
        if (!connectFromIntent(getIntent())) showSetup(null);
    }

    @Override protected void onStart() {
        super.onStart();
        foreground = true;
        suppressAutoConnect = false;
        attemptedEndpoint = "";
        if (session == null) {
            discovery.start();
            onHostsChanged();
        }
    }

    @Override protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        connectFromIntent(intent);
    }

    private boolean connectFromIntent(Intent intent) {
        String link = intent.getStringExtra("pairing");
        intent.removeExtra("pairing");
        if (link == null) return false;
        connectLink(link);
        return true;
    }

    private void connectLink(String link) {
        Pairing pairing;
        try {
            pairing = Pairing.parse(link);
        } catch (IllegalArgumentException error) {
            if (session == null && setupStatus != null) {
                setupStatus.setText("Paste the NoScreen pairing link shown on your computer.");
                setupStatus.setVisibility(View.VISIBLE);
            } else if (session == null) {
                showSetup("Paste the NoScreen pairing link shown on your computer.");
            }
            return;
        }
        lastLink = pairing.isLoopback() ? "" : link.trim();
        String name = pairing.isLoopback() ? "USB" : pairing.host;
        for (HostDiscovery.Host host : discovery.hosts.values()) {
            if (pairing.fingerprint().equals(host.fingerprint)) {
                name = host.name;
                break;
            }
        }
        connect(pairing, name);
    }

    private void showSetup(String error) {
        disconnect();
        setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED);
        setFullscreen(false);
        getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);

        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(BACKGROUND);
        root.setFitsSystemWindows(true);
        ScrollView scroll = new ScrollView(this);
        scroll.setClipToPadding(false);
        scroll.setFillViewport(true);
        root.addView(scroll, new FrameLayout.LayoutParams(dp(464), -1, Gravity.CENTER));
        root.addOnLayoutChangeListener((view, l, t, r, b, pl, pt, pr, pb) -> {
            int width = Math.min(dp(464), root.getWidth() - root.getPaddingLeft() - root.getPaddingRight());
            if (width > 0 && scroll.getLayoutParams().width != width) {
                scroll.setLayoutParams(new FrameLayout.LayoutParams(width, -1, Gravity.CENTER));
            }
        });

        LinearLayout content = column();
        content.setGravity(Gravity.CENTER_VERTICAL);
        content.setPadding(dp(24), dp(28), dp(24), dp(28));
        scroll.addView(content, new ScrollView.LayoutParams(-1, -2));

        LinearLayout header = new LinearLayout(this);
        header.setGravity(Gravity.CENTER_VERTICAL);
        ImageView logo = new ImageView(this);
        logo.setImageResource(R.drawable.noscreen);
        header.addView(logo, new LinearLayout.LayoutParams(dp(44), dp(44)));
        TextView title = text("NoScreen", 30, TEXT);
        title.setTypeface(Typeface.DEFAULT, Typeface.BOLD);
        LinearLayout.LayoutParams titleLayout = new LinearLayout.LayoutParams(0, -2, 1);
        titleLayout.leftMargin = dp(12);
        header.addView(title, titleLayout);
        Button settingsButton = button("Settings", BUTTON, TEXT);
        settingsButton.setOnClickListener(view -> showSettings());
        header.addView(settingsButton, new LinearLayout.LayoutParams(-2, dp(44)));
        add(content, header, 0);
        addGestureTipsButton(content, 12);

        TextView nearby = text("Nearby computers", 18, TEXT);
        nearby.setTypeface(Typeface.DEFAULT, Typeface.BOLD);
        add(content, nearby, 24);
        hostList = column();
        add(content, hostList, 7);

        TextView pairingLabel = text("Pair over Wi-Fi", 18, TEXT);
        pairingLabel.setTypeface(Typeface.DEFAULT, Typeface.BOLD);
        add(content, pairingLabel, 22);
        add(content, text("Copy the pairing link from NoScreen on your computer.", 14, MUTED), 4);

        linkField = new EditText(this);
        linkField.setSingleLine(true);
        linkField.setTextSize(15);
        linkField.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI
                | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        linkField.setTextColor(TEXT);
        linkField.setHintTextColor(MUTED);
        linkField.setHint("Pairing link");
        linkField.setText(lastLink);
        linkField.setSaveEnabled(false);
        if (Build.VERSION.SDK_INT >= 26) linkField.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
        linkField.setPadding(dp(14), dp(12), dp(14), dp(12));
        GradientDrawable field = rounded(PANEL);
        field.setStroke(dp(1), 0xff373f59);
        linkField.setBackground(field);
        add(content, linkField, 10);

        LinearLayout actions = new LinearLayout(this);
        add(content, actions, 10);
        Button paste = button("Paste", BUTTON, TEXT);
        paste.setOnClickListener(view -> {
            ClipboardManager clipboard = (ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
            ClipData clip = clipboard.getPrimaryClip();
            if (clip != null && clip.getItemCount() > 0) linkField.setText(clip.getItemAt(0).coerceToText(this));
        });
        actions.addView(paste, new LinearLayout.LayoutParams(dp(90), dp(48)));

        Button connect = button("Connect", ACCENT, INK);
        LinearLayout.LayoutParams grow = new LinearLayout.LayoutParams(0, dp(48), 1);
        grow.leftMargin = dp(10);
        actions.addView(connect, grow);
        connect.setOnClickListener(view -> connectFromField());
        linkField.setOnEditorActionListener((view, action, event) -> {
            if (event != null && (event.getKeyCode() != KeyEvent.KEYCODE_ENTER
                    || event.getAction() != KeyEvent.ACTION_UP)) return false;
            connectFromField();
            return true;
        });
        setupStatus = text(error, 14, 0xffffb6bd);
        setupStatus.setVisibility(error == null ? View.GONE : View.VISIBLE);
        add(content, setupStatus, 10);
        add(content, text("For USB, start the session on your computer with the cable connected.", 14, MUTED), 16);
        content.setFocusableInTouchMode(true);
        content.requestFocus();
        setContentView(root);

        if (foreground) discovery.start();
        updateHosts();
    }

    private void connectFromField() {
        InputMethodManager input = (InputMethodManager) getSystemService(INPUT_METHOD_SERVICE);
        input.hideSoftInputFromWindow(linkField.getWindowToken(), 0);
        connectLink(linkField.getText().toString());
    }

    private void onHostsChanged() {
        if (session != null || hostList == null) return;
        updateHosts();
        maybeAutoConnect();
    }

    private void updateHosts() {
        hostList.removeAllViews();
        if (discovery.hosts.isEmpty()) {
            add(hostList, text(discovery.unavailable ? "Network discovery is unavailable."
                    : "Looking for NoScreen on this network…", 14, MUTED), 2);
            return;
        }
        for (HostDiscovery.Host host : discovery.hosts.values()) {
            Pairing pairing = pairedHosts.pairingFor(host);
            Button hostButton = button(host.name + "\n" + (pairing == null ? "Pairing link required"
                    : "Connect"), PANEL, TEXT);
            hostButton.setGravity(Gravity.CENTER_VERTICAL | Gravity.START);
            hostButton.setPadding(dp(14), dp(10), dp(14), dp(10));
            hostButton.setOnClickListener(view -> {
                if (pairing != null) {
                    connect(pairing, host.name);
                } else {
                    linkField.requestFocus();
                    setupStatus.setText("Paste the pairing link from " + host.name + ".");
                    setupStatus.setVisibility(View.VISIBLE);
                }
            });
            add(hostList, hostButton, 6);
        }
    }

    private void maybeAutoConnect() {
        if (!foreground || session != null || settingsDialog != null || tipsDialog != null || suppressAutoConnect
                || !settings.getBoolean(AUTO, true)) return;
        for (HostDiscovery.Host host : discovery.hosts.values()) {
            if (!host.fingerprint.equals(pairedHosts.preferred())) continue;
            Pairing pairing = pairedHosts.pairingFor(host);
            if (pairing == null) continue;
            String endpoint = host.fingerprint + "/" + host.address + "/" + host.port;
            if (endpoint.equals(attemptedEndpoint)) return;
            long elapsed = SystemClock.elapsedRealtime() - attemptedAt;
            if (elapsed < 2000) {
                hostList.postDelayed(this::maybeAutoConnect, 2000 - elapsed);
                return;
            }
            attemptedAt = SystemClock.elapsedRealtime();
            attemptedEndpoint = endpoint;
            connect(pairing, host.name);
            return;
        }
    }

    private void connect(Pairing pairing, String name) {
        disconnect();
        discovery.stop();
        session = new Session(pairing, name);
        applyOrientation();
        setFullscreen(true);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        setContentView(session.root);
    }

    private final class Session {
        final Pairing pairing;
        final String name;
        final FrameLayout root;
        final SurfaceView video;
        final TextView status;
        Receiver receiver;
        StreamInput controls;
        Wire.Format format;
        boolean desktopControl;
        boolean canRotate;
        boolean controlFailed;

        Session(Pairing pairing, String name) {
            this.pairing = pairing;
            this.name = name;
            root = new FrameLayout(MainActivity.this);
            root.setBackgroundColor(Color.BLACK);
            video = new SurfaceView(MainActivity.this);
            if (Build.VERSION.SDK_INT >= 34) {
                video.setSurfaceLifecycle(SurfaceView.SURFACE_LIFECYCLE_FOLLOWS_ATTACHMENT);
            }
            root.addView(video, new FrameLayout.LayoutParams(-1, -1, Gravity.CENTER));
            status = text("Connecting to " + name + "…", 16, TEXT);
            status.setGravity(Gravity.CENTER);
            status.setBackgroundColor(BACKGROUND);
            root.addView(status, new FrameLayout.LayoutParams(-1, -1));
            root.addOnLayoutChangeListener((view, l, t, r, b, pl, pt, pr, pb) -> fit());
            video.getHolder().addCallback(new SurfaceHolder.Callback() {
                @Override public void surfaceCreated(SurfaceHolder holder) {
                    if (session != Session.this || receiver != null) return;
                    startReceiver(holder);
                }

                @Override public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {}

                @Override public void surfaceDestroyed(SurfaceHolder holder) {
                    if (session != Session.this) return;
                    if (controls != null) controls.reset();
                    if (receiver != null) receiver.close();
                    receiver = null;
                    controls = null;
                    status.setText("Reconnecting to " + name + "…");
                    status.setVisibility(View.VISIBLE);
                }
            });
        }

        void startReceiver(SurfaceHolder holder) {
            Receiver[] active = new Receiver[1];
            Receiver.Listener listener = new Receiver.Listener() {
                void update(Runnable action) {
                    runOnUiThread(() -> {
                        if (session == Session.this && receiver == active[0]) action.run();
                    });
                }

                @Override public void ready(Wire.Format received, boolean input, boolean rotate) {
                    update(() -> {
                        if (!pairing.isLoopback()) pairedHosts.remember(pairing);
                        lastLink = "";
                        desktopControl = input;
                        canRotate = rotate;
                        showFormat(received, "Waiting for the desktop…");
                    });
                }

                @Override public void formatChanged(Wire.Format received) {
                    update(() -> showFormat(received, "Rotating the desktop…"));
                }

                @Override public void firstFrame() {
                    update(() -> status.setVisibility(View.GONE));
                }

                @Override public void controlUnavailable() {
                    update(() -> {
                        controlFailed = true;
                        if (desktopControl) Toast.makeText(MainActivity.this,
                                "The computer’s control connection was lost.", Toast.LENGTH_SHORT).show();
                    });
                }

                @Override public void failed(String message) {
                    update(() -> {
                        attemptedEndpoint = pairing.fingerprint() + "/" + pairing.host + "/" + pairing.port;
                        showSetup(message);
                    });
                }
            };
            active[0] = new Receiver(pairing, holder.getSurface(),
                    getWindowManager().getDefaultDisplay().getMode(), portrait(), renderLead(), listener);
            receiver = active[0];
            controlFailed = false;
            controls = new StreamInput(video, receiver, MainActivity.this::showSettings);
            applyControls();
            new Thread(receiver, "noscreen-video").start();
        }

        void showFormat(Wire.Format received, String message) {
            format = received;
            fit();
            status.setText(message);
            status.setVisibility(View.VISIBLE);
        }

        void fit() {
            if (format == null || root.getWidth() == 0 || root.getHeight() == 0) return;
            float scale = Math.min((float) root.getWidth() / format.width, (float) root.getHeight() / format.height);
            int width = Math.round(format.width * scale);
            int height = Math.round(format.height * scale);
            if (video.getLayoutParams().width != width || video.getLayoutParams().height != height) {
                video.setLayoutParams(new FrameLayout.LayoutParams(width, height, Gravity.CENTER));
            }
        }
    }

    private void applyControls() {
        if (session == null || session.controls == null) return;
        StreamInput input = session.controls;
        input.touchEnabled = settings.getBoolean(TOUCH, true);
        input.touchpad = settings.getBoolean(TOUCHPAD, false);
        input.mouseEnabled = settings.getBoolean(MOUSE, true);
        input.keyboardEnabled = settings.getBoolean(KEYBOARD, true);
        input.pointerSpeed = POINTER_GAIN[option(POINTER_SPEED, 1, POINTER_GAIN.length)];
        input.settingsFingers = SETTINGS_FINGERS[option(SETTINGS_GESTURE, 0, SETTINGS_FINGERS.length)];
    }

    private void applyOrientation() {
        int orientation = option(ORIENTATION, 0, 3);
        int requested = orientation == 1 ? ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
                : (orientation == 2 ? ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
                : ActivityInfo.SCREEN_ORIENTATION_FULL_SENSOR);
        if (getRequestedOrientation() != requested) setRequestedOrientation(requested);
        if (session != null && session.receiver != null) session.receiver.setPortrait(portrait());
    }

    private boolean portrait() {
        int orientation = option(ORIENTATION, 0, 3);
        return orientation == 1 || (orientation == 0
                && getResources().getConfiguration().orientation == Configuration.ORIENTATION_PORTRAIT);
    }

    private int renderLead() {
        return LEAD_MS[option(PRESENTATION, DEFAULT_LEAD_OPTION, LEAD_MS.length)];
    }

    @Override public void onConfigurationChanged(Configuration config) {
        super.onConfigurationChanged(config);
        if (session != null && session.receiver != null) {
            if (session.controls != null) session.controls.reset();
            session.receiver.setPortrait(portrait());
        }
    }

    private void showSettings() {
        if (settingsDialog != null) return;
        if (session != null && session.controls != null) session.controls.reset();
        ScrollView scroll = new ScrollView(this);
        LinearLayout content = column();
        content.setPadding(dp(20), dp(8), dp(20), dp(16));
        scroll.addView(content);

        addGestureTipsButton(content, 0);
        settingToggle(content, "Connect automatically", AUTO, true);
        settingChoice(content, "Display orientation", ORIENTATION, 0,
                "Automatic", "Portrait", "Landscape");
        settingChoice(content, "Frame buffering", PRESENTATION, DEFAULT_LEAD_OPTION,
                "Off (lowest latency)", "8 ms", "16 ms");
        settingToggle(content, "Touch control", TOUCH, true);
        settingChoice(content, "Touch mode", TOUCHPAD, 0, "Direct touch", "Touchpad");
        if (settings.getBoolean(TOUCHPAD, false)) {
            settingChoice(content, "Touchpad pointer speed", POINTER_SPEED, 1, "Slow", "Normal", "Fast");
        }
        settingToggle(content, "External mouse", MOUSE, true);
        settingToggle(content, "External keyboard", KEYBOARD, true);
        settingChoice(content, "Open settings with", SETTINGS_GESTURE, 0,
                "Three-finger tap", "Four-finger tap", "Back only");
        if (session != null && session.format != null) {
            if (!session.desktopControl || session.controlFailed) {
                add(content, text(session.controlFailed ? "The control connection is unavailable."
                        : "Remote input is disabled on this computer.", 13, MUTED), 8);
            }
            if (!session.canRotate) {
                add(content, text("This session keeps the computer’s capture orientation.", 13, MUTED), 6);
            }
        }

        AlertDialog.Builder builder = new AlertDialog.Builder(this)
                .setTitle("NoScreen settings").setView(scroll)
                .setPositiveButton("Done", (dialog, which) -> {});
        if (session != null) {
            builder.setNeutralButton("Disconnect", (dialog, which) -> {
                suppressAutoConnect = true;
                showSetup(null);
            });
        }
        settingsDialog = builder.create();
        settingsDialog.setOnDismissListener(dialog -> {
            if (settingsDialog != dialog) return;
            settingsDialog = null;
            if (session != null) setFullscreen(true);
            else maybeAutoConnect();
        });
        settingsDialog.show();
    }

    private void addGestureTipsButton(LinearLayout content, int topMargin) {
        Button tips = button("Gesture tips", BUTTON, TEXT);
        tips.setMinHeight(dp(48));
        tips.setOnClickListener(view -> showGestureTips());
        add(content, tips, topMargin);
    }

    private void showGestureTips() {
        if (tipsDialog != null) return;

        ScrollView scroll = new ScrollView(this);
        LinearLayout tips = column();
        tips.setPadding(dp(20), dp(6), dp(20), dp(18));
        scroll.addView(tips);

        int fingers = SETTINGS_FINGERS[option(SETTINGS_GESTURE, 0, SETTINGS_FINGERS.length)];
        String settingsGesture = fingers == 0 ? "Use Android Back while viewing the desktop."
                : "Tap with " + (fingers == 3 ? "three" : "four")
                + " fingers at once, then lift them. Android Back also opens settings.";
        addTip(tips, "Open settings", settingsGesture);

        boolean touchpad = settings.getBoolean(TOUCHPAD, false);
        boolean touchEnabled = settings.getBoolean(TOUCH, true);
        if (!touchEnabled) {
            addTip(tips, "Touch control is off", "Enable Touch control in NoScreen settings to use your "
                    + "fingers as a mouse.");
        }
        addTip(tips, touchEnabled && !touchpad ? "Direct touch · current mode" : "Direct touch",
                "Tap a spot on the desktop to left-click. To drag an item, touch it and slide one finger.");
        addTip(tips, touchEnabled && touchpad ? "Touchpad · current mode" : "Touchpad",
                "Slide one finger to move the pointer. Tap to left-click. Hold a finger still until the "
                        + "click starts, then slide to drag. You can also double-tap and keep the second tap held.");
        addTip(tips, "Right-click and scroll", "In either touch mode, tap with two fingers to right-click. "
                + "Slide two fingers together to scroll vertically or horizontally.");
        addTip(tips, "Mouse and keyboard", "Connect a Bluetooth or USB mouse or keyboard to Android. "
                + "Leave External mouse and External keyboard enabled in NoScreen settings to pass "
                + "clicks, the scroll wheel, and keystrokes to a computer that allows remote control.");
        int lead = renderLead();
        addTip(tips, lead == 0 ? "Frame buffering · off" : "Frame buffering · " + lead + " ms",
                "Choose Off for the quickest response. Try 8 ms or 16 ms if video looks uneven.");

        tipsDialog = new AlertDialog.Builder(this).setTitle("Gesture tips").setView(scroll)
                .setPositiveButton("Done", null).create();
        tipsDialog.setOnDismissListener(dialog -> {
            if (tipsDialog != dialog) return;
            tipsDialog = null;
            if (session == null) maybeAutoConnect();
        });
        tipsDialog.show();
    }

    private void addTip(LinearLayout tips, String title, String body) {
        LinearLayout card = column();
        card.setBackground(rounded(PANEL));
        card.setPadding(dp(14), dp(12), dp(14), dp(12));
        TextView heading = text(title, 15, TEXT);
        heading.setTypeface(Typeface.DEFAULT, Typeface.BOLD);
        TextView description = text(body, 14, MUTED);
        description.setLineSpacing(dp(2), 1f);
        add(card, heading, 0);
        add(card, description, 5);
        add(tips, card, 8);
    }

    private void settingToggle(LinearLayout content, String label, String key, boolean fallback) {
        android.widget.Switch toggle = new android.widget.Switch(this);
        toggle.setMinHeight(dp(48));
        toggle.setText(label);
        toggle.setTextColor(TEXT);
        toggle.setChecked(settings.getBoolean(key, fallback));
        toggle.setOnCheckedChangeListener((button, checked) -> {
            settings.edit().putBoolean(key, checked).apply();
            applyControls();
        });
        add(content, toggle, 4);
    }

    private void settingChoice(LinearLayout content, String label, String key, int fallback, String... values) {
        boolean touchMode = TOUCHPAD.equals(key);
        int current = touchMode ? (settings.getBoolean(key, false) ? 1 : 0)
                : option(key, fallback, values.length);
        Button choice = button(label + "\n" + values[current], BUTTON, TEXT);
        choice.setGravity(Gravity.CENTER_VERTICAL | Gravity.START);
        choice.setPadding(dp(12), dp(7), dp(12), dp(7));
        choice.setOnClickListener(view -> {
            choiceDialog = new AlertDialog.Builder(this).setTitle(label)
                .setSingleChoiceItems(values, touchMode ? (settings.getBoolean(key, false) ? 1 : 0)
                        : option(key, fallback, values.length), (dialog, which) -> {
                    dialog.dismiss();
                    if (touchMode) {
                        settings.edit().putBoolean(key, which == 1).apply();
                    } else {
                        settings.edit().putInt(key, which).apply();
                    }
                    choice.setText(label + "\n" + values[which]);
                    applyControls();
                    if (session != null) {
                        if (ORIENTATION.equals(key)) applyOrientation();
                        if (session.receiver != null) session.receiver.setRenderLead(renderLead());
                    }
                    if (touchMode) {
                        AlertDialog old = settingsDialog;
                        settingsDialog = null;
                        if (old != null) old.dismiss();
                        showSettings();
                    }
                }).setNegativeButton("Cancel", null).create();
            choiceDialog.setOnDismissListener(dialog -> {
                if (choiceDialog == dialog) choiceDialog = null;
            });
            choiceDialog.show();
        });
        add(content, choice, 5);
    }

    private int option(String key, int fallback, int count) {
        int value = settings.getInt(key, fallback);
        return value >= 0 && value < count ? value : fallback;
    }

    private void setFullscreen(boolean fullscreen) {
        View decor = getWindow().getDecorView();
        if (Build.VERSION.SDK_INT >= 28) {
            WindowManager.LayoutParams window = getWindow().getAttributes();
            window.layoutInDisplayCutoutMode = !fullscreen
                    ? WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_DEFAULT
                    : (Build.VERSION.SDK_INT >= 30
                        ? WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
                        : WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES);
            getWindow().setAttributes(window);
        }
        if (Build.VERSION.SDK_INT >= 30) {
            getWindow().setDecorFitsSystemWindows(!fullscreen);
            WindowInsetsController bars = getWindow().getInsetsController();
            if (bars != null) {
                bars.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
                if (fullscreen) bars.hide(WindowInsets.Type.systemBars());
                else bars.show(WindowInsets.Type.systemBars());
            }
        } else {
            decor.setSystemUiVisibility(fullscreen
                    ? View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY | View.SYSTEM_UI_FLAG_FULLSCREEN
                    | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                    | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION | View.SYSTEM_UI_FLAG_LAYOUT_STABLE : 0);
        }
    }

    private void disconnect() {
        Session previous = session;
        session = null;
        if (previous != null) {
            if (previous.controls != null) previous.controls.reset();
            if (previous.receiver != null) previous.receiver.close();
        }
        if (tipsDialog != null) {
            AlertDialog dialog = tipsDialog;
            tipsDialog = null;
            dialog.dismiss();
        }
        if (choiceDialog != null) {
            AlertDialog dialog = choiceDialog;
            choiceDialog = null;
            dialog.dismiss();
        }
        if (settingsDialog != null) {
            AlertDialog dialog = settingsDialog;
            settingsDialog = null;
            dialog.dismiss();
        }
    }

    @Override public boolean dispatchTouchEvent(MotionEvent event) {
        if (session != null && session.controls != null && settingsDialog == null && session.controls.touch(event)) {
            return true;
        }
        return super.dispatchTouchEvent(event);
    }

    @Override public boolean dispatchGenericMotionEvent(MotionEvent event) {
        if (session != null && session.controls != null && settingsDialog == null && session.controls.mouse(event)) {
            return true;
        }
        return super.dispatchGenericMotionEvent(event);
    }

    @Override public boolean dispatchKeyEvent(KeyEvent event) {
        if (session != null && session.controls != null && settingsDialog == null && session.controls.key(event)) {
            return true;
        }
        return super.dispatchKeyEvent(event);
    }

    @Override public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (session == null) return;
        if (!focused && session.controls != null) session.controls.reset();
        if (focused && settingsDialog == null) setFullscreen(true);
    }

    @Override public void onBackPressed() {
        if (session != null) showSettings();
        else super.onBackPressed();
    }

    @Override protected void onStop() {
        foreground = false;
        discovery.stop();
        if (session != null) showSetup(null);
        super.onStop();
    }

    private LinearLayout column() {
        LinearLayout layout = new LinearLayout(this);
        layout.setOrientation(LinearLayout.VERTICAL);
        return layout;
    }

    private TextView text(String value, int size, int color) {
        TextView view = new TextView(this);
        view.setText(value);
        view.setTextSize(size);
        view.setTextColor(color);
        return view;
    }

    private Button button(String value, int background, int color) {
        Button button = new Button(this);
        button.setText(value);
        button.setAllCaps(false);
        button.setTextColor(color);
        button.setTypeface(Typeface.DEFAULT, Typeface.BOLD);
        button.setBackground(rounded(background));
        return button;
    }

    private GradientDrawable rounded(int color) {
        GradientDrawable rounded = new GradientDrawable();
        rounded.setCornerRadius(dp(12));
        rounded.setColor(color);
        return rounded;
    }

    private void add(LinearLayout layout, View view, int top) {
        LinearLayout.LayoutParams params = new LinearLayout.LayoutParams(-1, -2);
        params.topMargin = dp(top);
        layout.addView(view, params);
    }

    private int dp(int value) {
        return Math.round(value * getResources().getDisplayMetrics().density);
    }
}
