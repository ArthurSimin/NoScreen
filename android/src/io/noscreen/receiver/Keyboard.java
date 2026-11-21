package io.noscreen.receiver;

import android.view.KeyEvent;

import static android.view.KeyEvent.*;

final class Keyboard {
    private static final int[] LETTERS = {
            30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50,
            49, 24, 25, 16, 19, 31, 20, 22, 47, 17, 45, 21, 44
    };
    private static final int[] NUMPAD = { 82, 79, 80, 81, 75, 76, 77, 71, 72, 73 };

    static int evdev(KeyEvent event) {
        int code = event.getKeyCode();
        if (code >= KEYCODE_A && code <= KEYCODE_Z) return LETTERS[code - KEYCODE_A];
        if (code >= KEYCODE_1 && code <= KEYCODE_9) return 2 + code - KEYCODE_1;
        if (code >= KEYCODE_F1 && code <= KEYCODE_F10) return 59 + code - KEYCODE_F1;
        if (code >= KEYCODE_NUMPAD_0 && code <= KEYCODE_NUMPAD_9) return NUMPAD[code - KEYCODE_NUMPAD_0];
        switch (code) {
            case KEYCODE_ESCAPE: return 1;
            case KEYCODE_0: return 11;
            case KEYCODE_MINUS: return 12;
            case KEYCODE_EQUALS: return 13;
            case KEYCODE_DEL: return 14;
            case KEYCODE_TAB: return 15;
            case KEYCODE_LEFT_BRACKET: return 26;
            case KEYCODE_RIGHT_BRACKET: return 27;
            case KEYCODE_ENTER: return 28;
            case KEYCODE_CTRL_LEFT: return 29;
            case KEYCODE_SEMICOLON: return 39;
            case KEYCODE_APOSTROPHE: return 40;
            case KEYCODE_GRAVE: return 41;
            case KEYCODE_SHIFT_LEFT: return 42;
            case KEYCODE_BACKSLASH: return 43;
            case KEYCODE_COMMA: return 51;
            case KEYCODE_PERIOD: return 52;
            case KEYCODE_SLASH: return 53;
            case KEYCODE_SHIFT_RIGHT: return 54;
            case KEYCODE_NUMPAD_MULTIPLY: return 55;
            case KEYCODE_ALT_LEFT: return 56;
            case KEYCODE_SPACE: return 57;
            case KEYCODE_CAPS_LOCK: return 58;
            case KEYCODE_NUM_LOCK: return 69;
            case KEYCODE_SCROLL_LOCK: return 70;
            case KEYCODE_NUMPAD_SUBTRACT: return 74;
            case KEYCODE_NUMPAD_ADD: return 78;
            case KEYCODE_NUMPAD_DOT: return 83;
            case KEYCODE_F11: return 87;
            case KEYCODE_F12: return 88;
            case KEYCODE_NUMPAD_ENTER: return 96;
            case KEYCODE_CTRL_RIGHT: return 97;
            case KEYCODE_NUMPAD_DIVIDE: return 98;
            case KEYCODE_SYSRQ: return 99;
            case KEYCODE_ALT_RIGHT: return 100;
            case KEYCODE_MOVE_HOME: return 102;
            case KEYCODE_DPAD_UP: return 103;
            case KEYCODE_PAGE_UP: return 104;
            case KEYCODE_DPAD_LEFT: return 105;
            case KEYCODE_DPAD_RIGHT: return 106;
            case KEYCODE_MOVE_END: return 107;
            case KEYCODE_DPAD_DOWN: return 108;
            case KEYCODE_PAGE_DOWN: return 109;
            case KEYCODE_INSERT: return 110;
            case KEYCODE_FORWARD_DEL: return 111;
            case KEYCODE_VOLUME_MUTE: return 113;
            case KEYCODE_VOLUME_DOWN: return 114;
            case KEYCODE_VOLUME_UP: return 115;
            case KEYCODE_NUMPAD_EQUALS: return 117;
            case KEYCODE_BREAK: return 119;
            case KEYCODE_NUMPAD_COMMA: return 121;
            case KEYCODE_META_LEFT: return 125;
            case KEYCODE_META_RIGHT: return 126;
            case KEYCODE_MENU: return 127;
            case KEYCODE_MEDIA_NEXT: return 163;
            case KEYCODE_MEDIA_PLAY_PAUSE: return 164;
            case KEYCODE_MEDIA_PREVIOUS: return 165;
            case KEYCODE_MEDIA_STOP: return 166;
            default:
                int scan = event.getScanCode();
                return scan >= 1 && scan <= 255 ? scan : 0;
        }
    }

    private Keyboard() {}
}
