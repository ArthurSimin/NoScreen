package io.noscreen.receiver;

import android.os.Handler;
import android.os.Looper;
import android.view.InputDevice;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewConfiguration;

final class StreamInput {
    private static final int LEFT = 272;
    private static final int RIGHT = 273;
    private static final int FIXED = 256;
    private static final int WHEEL_PIXELS = 15;
    private static final int[] MOUSE_ANDROID = {
            MotionEvent.BUTTON_PRIMARY, MotionEvent.BUTTON_SECONDARY, MotionEvent.BUTTON_TERTIARY,
            MotionEvent.BUTTON_BACK, MotionEvent.BUTTON_FORWARD
    };

    private final View video;
    private final Receiver receiver;
    private final Runnable openSettings;
    private final Handler handler = new Handler(Looper.getMainLooper());
    private final int[] videoOffset = new int[2];
    private final int[] gestureIds = new int[4];
    private final float[] gestureX = new float[4];
    private final float[] gestureY = new float[4];
    private final float slop;
    private final float density;
    private final Runnable hold = this::holdToDrag;

    boolean touchEnabled;
    boolean mouseEnabled;
    boolean keyboardEnabled;
    boolean touchpad;
    float pointerSpeed = 1f;
    int settingsFingers;

    private float startX;
    private float startY;
    private float lastX;
    private float lastY;
    private int maxFingers;
    private int mouseButtons;
    private long lastTapTime;
    private boolean moved;
    private boolean touchAccepted;
    private boolean dragging;
    private boolean scrolled;

    StreamInput(View video, Receiver receiver, Runnable openSettings) {
        this.video = video;
        this.receiver = receiver;
        this.openSettings = openSettings;
        slop = ViewConfiguration.get(video.getContext()).getScaledTouchSlop();
        density = video.getResources().getDisplayMetrics().density;
    }

    boolean touch(MotionEvent event) {
        if (event.isFromSource(InputDevice.SOURCE_MOUSE)) return mouse(event);
        if (!event.isFromSource(InputDevice.SOURCE_TOUCHSCREEN) || (!touchEnabled && settingsFingers == 0)) {
            return false;
        }
        int action = event.getActionMasked();
        int count = event.getPointerCount();
        float x = event.getX();
        float y = event.getY();
        if (count == 2 && (action == MotionEvent.ACTION_POINTER_DOWN || action == MotionEvent.ACTION_MOVE)) {
            x = (x + event.getX(1)) / 2f;
            y = (y + event.getY(1)) / 2f;
        }
        switch (action) {
            case MotionEvent.ACTION_DOWN:
                video.requestUnbufferedDispatch(event);
                handler.removeCallbacks(hold);
                moved = dragging = scrolled = false;
                maxFingers = 1;
                touchAccepted = touchEnabled && (touchpad || insideVideo(x, y));
                startX = lastX = x;
                startY = lastY = y;
                if (touchAccepted && touchpad) {
                    if (lastTapTime != 0 && event.getEventTime() - lastTapTime
                            <= ViewConfiguration.getDoubleTapTimeout()) {
                        holdToDrag();
                    } else {
                        handler.postDelayed(hold, ViewConfiguration.getLongPressTimeout());
                    }
                }
                return true;
            case MotionEvent.ACTION_POINTER_DOWN:
                handler.removeCallbacks(hold);
                releaseDrag();
                maxFingers = Math.max(count, maxFingers);
                if (count == 2) {
                    startX = lastX = x;
                    startY = lastY = y;
                } else if (count <= gestureIds.length) {
                    for (int i = 0; i < count; i++) {
                        gestureIds[i] = event.getPointerId(i);
                        gestureX[i] = event.getX(i);
                        gestureY[i] = event.getY(i);
                    }
                }
                return true;
            case MotionEvent.ACTION_MOVE:
                if (count == 1 && maxFingers == 1) {
                    boolean pastSlop = pastSlop(x, y);
                    if (pastSlop) {
                        handler.removeCallbacks(hold);
                        if (!touchpad && touchAccepted && !dragging) {
                            absolute(startX, startY);
                            button(LEFT, true);
                            dragging = true;
                        }
                        moved = true;
                    }
                    if (touchAccepted) {
                        if (touchpad && (moved || dragging)) relative(x - lastX, y - lastY);
                        else if (dragging) absolute(x, y);
                    }
                } else if (count == 2 && maxFingers == 2 && (scrolled || pastSlop(x, y))) {
                    if (touchAccepted) {
                        float originX = scrolled ? lastX : startX;
                        float originY = scrolled ? lastY : startY;
                        scroll((originX - x) / density, (originY - y) / density);
                    }
                    scrolled = true;
                    moved = true;
                } else if (maxFingers >= 3 && maxFingers <= gestureIds.length) {
                    for (int i = 0; i < maxFingers; i++) {
                        int index = event.findPointerIndex(gestureIds[i]);
                        if (index >= 0
                                && (Math.abs(event.getX(index) - gestureX[i]) > slop * 2
                                || Math.abs(event.getY(index) - gestureY[i]) > slop * 2)) {
                            moved = true;
                        }
                    }
                }
                lastX = x;
                lastY = y;
                return true;
            case MotionEvent.ACTION_POINTER_UP:
                return true;
            case MotionEvent.ACTION_UP:
                handler.removeCallbacks(hold);
                if (dragging && maxFingers == 1) {
                    if (touchpad) relative(x - lastX, y - lastY);
                    else absolute(x, y);
                }
                boolean wasDragging = dragging;
                releaseDrag();
                long duration = event.getEventTime() - event.getDownTime();
                boolean tap = !moved && !wasDragging && duration <= ViewConfiguration.getLongPressTimeout();
                if (tap && maxFingers == settingsFingers) {
                    reset();
                    openSettings.run();
                } else if (tap && touchAccepted && (maxFingers == 1 || maxFingers == 2)) {
                    if (!touchpad) absolute(startX, startY);
                    click(maxFingers == 1 ? LEFT : RIGHT);
                    lastTapTime = maxFingers == 1 ? event.getEventTime() : 0;
                } else {
                    lastTapTime = 0;
                }
                maxFingers = 0;
                touchAccepted = false;
                return true;
            case MotionEvent.ACTION_CANCEL:
                handler.removeCallbacks(hold);
                releaseDrag();
                maxFingers = 0;
                touchAccepted = false;
                lastTapTime = 0;
                return true;
            default:
                return true;
        }
    }

    boolean mouse(MotionEvent event) {
        if (!mouseEnabled || !event.isFromSource(InputDevice.SOURCE_MOUSE) || !receiver.canSendInput()) return false;
        int action = event.getActionMasked();
        switch (action) {
            case MotionEvent.ACTION_DOWN:
            case MotionEvent.ACTION_UP:
            case MotionEvent.ACTION_MOVE:
            case MotionEvent.ACTION_HOVER_MOVE:
            case MotionEvent.ACTION_BUTTON_PRESS:
            case MotionEvent.ACTION_BUTTON_RELEASE:
            case MotionEvent.ACTION_SCROLL:
                absolute(event.getX(), event.getY());
                updateMouseButtons(event.getButtonState());
                if (action == MotionEvent.ACTION_SCROLL) {
                    scroll(event.getAxisValue(MotionEvent.AXIS_HSCROLL) * WHEEL_PIXELS,
                            -event.getAxisValue(MotionEvent.AXIS_VSCROLL) * WHEEL_PIXELS);
                }
                return true;
            case MotionEvent.ACTION_CANCEL:
                updateMouseButtons(0);
                return true;
            default:
                return false;
        }
    }

    boolean key(KeyEvent event) {
        if (!keyboardEnabled || !receiver.canSendInput()
                || !event.isFromSource(InputDevice.SOURCE_KEYBOARD)
                || event.getDevice() == null || event.getDevice().isVirtual()) return false;
        int action = event.getAction();
        if (action != KeyEvent.ACTION_DOWN && action != KeyEvent.ACTION_UP) return false;
        int key = Keyboard.evdev(event);
        if (key == 0) return false;
        if (event.getRepeatCount() == 0) {
            receiver.sendInput(Wire.KEY, action == KeyEvent.ACTION_DOWN ? 1 : 0, key, 0);
        }
        return true;
    }

    void reset() {
        handler.removeCallbacks(hold);
        releaseDrag();
        receiver.sendInput(Wire.RESET, 0, 0, 0);
        mouseButtons = 0;
        maxFingers = 0;
        touchAccepted = false;
        lastTapTime = 0;
    }

    private boolean pastSlop(float x, float y) {
        float dx = x - startX;
        float dy = y - startY;
        return dx * dx + dy * dy > slop * slop;
    }

    private void holdToDrag() {
        if (!touchAccepted || maxFingers != 1 || !receiver.canSendInput()) return;
        button(LEFT, true);
        dragging = true;
    }

    private void releaseDrag() {
        if (dragging) button(LEFT, false);
        dragging = false;
    }

    private void updateMouseButtons(int buttons) {
        int changed = buttons ^ mouseButtons;
        for (int i = 0; i < MOUSE_ANDROID.length; i++) {
            if ((changed & MOUSE_ANDROID[i]) != 0) button(LEFT + i, (buttons & MOUSE_ANDROID[i]) != 0);
        }
        mouseButtons = buttons;
    }

    private boolean insideVideo(float x, float y) {
        video.getLocationInWindow(videoOffset);
        return x >= videoOffset[0] && x < videoOffset[0] + video.getWidth()
                && y >= videoOffset[1] && y < videoOffset[1] + video.getHeight();
    }

    private void absolute(float x, float y) {
        video.getLocationInWindow(videoOffset);
        if (video.getWidth() < 1 || video.getHeight() < 1) return;
        receiver.sendInput(Wire.ABSOLUTE, 0,
                normalized(x - videoOffset[0], video.getWidth()),
                normalized(y - videoOffset[1], video.getHeight()));
    }

    private static int normalized(float value, int extent) {
        return Math.round(65535f * Math.max(0f, Math.min(1f, value / Math.max(1, extent - 1))));
    }

    private void relative(float dx, float dy) {
        sendMovement(Wire.RELATIVE, dx * pointerSpeed / density, dy * pointerSpeed / density);
    }

    private void scroll(float dx, float dy) {
        sendMovement(Wire.SCROLL, dx, dy);
    }

    private void sendMovement(int type, float dx, float dy) {
        int x = Math.round(dx * FIXED);
        int y = Math.round(dy * FIXED);
        if (x != 0 || y != 0) receiver.sendInput(type, 0, x, y);
    }

    private void button(int button, boolean down) {
        receiver.sendInput(Wire.BUTTON, down ? 1 : 0, button, 0);
    }

    private void click(int button) {
        button(button, true);
        button(button, false);
    }
}
