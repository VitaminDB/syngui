package syngui.android;

import android.app.Activity;
import android.content.Context;
import android.text.InputType;
import android.view.*;
import android.view.inputmethod.*;
import android.widget.FrameLayout;
import java.util.concurrent.ConcurrentLinkedQueue;

public class SynGuiInputHandler {
    private static SynGuiInputView inputView;
    private static InputMethodManager imm;
    static final ConcurrentLinkedQueue<String> events = new ConcurrentLinkedQueue<>();
    // Тип клавиатуры: true — цифровая, false — обычная (текст). Package-private,
    // чтобы SynGuiInputView мог прочитать в onCreateInputConnection.
    static volatile boolean numericInput = false;

    public static void setNumericInput(boolean numeric) {
        numericInput = numeric;
        if (inputView != null && imm != null) {
            inputView.post(() -> imm.restartInput(inputView));
        }
    }

    public static void register(Activity activity) {
        activity.runOnUiThread(() -> {
            inputView = new SynGuiInputView(activity);
            inputView.setLayoutParams(new FrameLayout.LayoutParams(1, 1));
            inputView.setAlpha(0f);
            inputView.setFocusable(true);
            inputView.setFocusableInTouchMode(true);

            ViewGroup root = (ViewGroup) activity.getWindow().getDecorView();
            root.addView(inputView);

            imm = (InputMethodManager) activity.getSystemService(Activity.INPUT_METHOD_SERVICE);

            // Колесо мыши (ACTION_SCROLL) winit на Android не отдаёт: ловим его
            // у окна раньше всех View и кладём в очередь событий ("W:…").
            Window window = activity.getWindow();
            Window.Callback cb = window.getCallback();
            if (cb != null && !(cb instanceof WheelCallback)) {
                window.setCallback(new WheelCallback(cb));
            }
        });
    }

    /**
     * Обёртка Window.Callback: всё делегирует активности, а у generic-событий
     * мыши вынимает прокрутку колесом. Событие очереди:
     *   "W:x,y,vscroll,hscroll" — курсор в физических пикселях окна и шаги
     *   колеса (AXIS_VSCROLL > 0 — от себя, вверх; AXIS_HSCROLL > 0 — вправо).
     */
    static final class WheelCallback implements Window.Callback {
        private final Window.Callback inner;

        WheelCallback(Window.Callback inner) {
            this.inner = inner;
        }

        @Override
        public boolean dispatchGenericMotionEvent(MotionEvent ev) {
            if (ev.getAction() == MotionEvent.ACTION_SCROLL) {
                float v = ev.getAxisValue(MotionEvent.AXIS_VSCROLL);
                float h = ev.getAxisValue(MotionEvent.AXIS_HSCROLL);
                // Shift + колесо — горизонтальная прокрутка, как в браузерах.
                if (h == 0f && (ev.getMetaState() & KeyEvent.META_SHIFT_ON) != 0) {
                    h = v;
                    v = 0f;
                }
                if (v != 0f || h != 0f) {
                    events.add("W:" + ev.getX() + "," + ev.getY() + "," + v + "," + h);
                    return true;
                }
            }
            return inner.dispatchGenericMotionEvent(ev);
        }

        @Override public boolean dispatchKeyEvent(KeyEvent e) { return inner.dispatchKeyEvent(e); }
        @Override public boolean dispatchKeyShortcutEvent(KeyEvent e) { return inner.dispatchKeyShortcutEvent(e); }
        @Override public boolean dispatchTouchEvent(MotionEvent e) { return inner.dispatchTouchEvent(e); }
        @Override public boolean dispatchTrackballEvent(MotionEvent e) { return inner.dispatchTrackballEvent(e); }
        @Override public boolean dispatchPopulateAccessibilityEvent(android.view.accessibility.AccessibilityEvent e) { return inner.dispatchPopulateAccessibilityEvent(e); }
        @Override public View onCreatePanelView(int id) { return inner.onCreatePanelView(id); }
        @Override public boolean onCreatePanelMenu(int id, Menu menu) { return inner.onCreatePanelMenu(id, menu); }
        @Override public boolean onPreparePanel(int id, View view, Menu menu) { return inner.onPreparePanel(id, view, menu); }
        @Override public boolean onMenuOpened(int id, Menu menu) { return inner.onMenuOpened(id, menu); }
        @Override public boolean onMenuItemSelected(int id, MenuItem item) { return inner.onMenuItemSelected(id, item); }
        @Override public void onWindowAttributesChanged(WindowManager.LayoutParams attrs) { inner.onWindowAttributesChanged(attrs); }
        @Override public void onContentChanged() { inner.onContentChanged(); }
        @Override public void onWindowFocusChanged(boolean hasFocus) { inner.onWindowFocusChanged(hasFocus); }
        @Override public void onAttachedToWindow() { inner.onAttachedToWindow(); }
        @Override public void onDetachedFromWindow() { inner.onDetachedFromWindow(); }
        @Override public void onPanelClosed(int id, Menu menu) { inner.onPanelClosed(id, menu); }
        @Override public boolean onSearchRequested() { return inner.onSearchRequested(); }
        @Override public boolean onSearchRequested(SearchEvent e) { return inner.onSearchRequested(e); }
        @Override public ActionMode onWindowStartingActionMode(ActionMode.Callback cb) { return inner.onWindowStartingActionMode(cb); }
        @Override public ActionMode onWindowStartingActionMode(ActionMode.Callback cb, int type) { return inner.onWindowStartingActionMode(cb, type); }
        @Override public void onActionModeStarted(ActionMode mode) { inner.onActionModeStarted(mode); }
        @Override public void onActionModeFinished(ActionMode mode) { inner.onActionModeFinished(mode); }
        @Override public void onProvideKeyboardShortcuts(java.util.List<KeyboardShortcutGroup> data, Menu menu, int deviceId) { inner.onProvideKeyboardShortcuts(data, menu, deviceId); }
        @Override public void onPointerCaptureChanged(boolean hasCapture) { inner.onPointerCaptureChanged(hasCapture); }
    }

    public static void showKeyboard() {
        if (inputView != null) {
            inputView.post(() -> {
                inputView.requestFocus();
                if (imm != null) {
                    imm.showSoftInput(inputView, InputMethodManager.SHOW_IMPLICIT);
                }
            });
        }
    }

    public static void hideKeyboard() {
        if (inputView != null && imm != null) {
            inputView.post(() -> {
                imm.hideSoftInputFromWindow(inputView.getWindowToken(), 0);
                inputView.clearFocus();
            });
        }
    }

    public static void setText(String text) {
        if (inputView != null) {
            inputView.post(() -> {
                inputView.currentText = text;
                inputView.cursorPos = text.length();
                inputView.composingStart = -1;
                inputView.composingEnd = -1;
                if (imm != null) {
                    imm.restartInput(inputView);
                }
            });
        }
    }

    public static String pollEvent() {
        return events.poll();
    }
}

/**
 * Invisible View — anchor for IME. Does not manage text itself.
 */
class SynGuiInputView extends View {
    String currentText = "";
    int cursorPos = 0;
    int composingStart = -1;
    int composingEnd = -1;

    public SynGuiInputView(Context context) {
        super(context);
    }

    @Override
    public boolean onCheckIsTextEditor() {
        return true;
    }

    @Override
    public InputConnection onCreateInputConnection(EditorInfo outAttrs) {
        // числа — с дробной частью и знаком (масштаб 1.25, сдвиг −0.3)
        outAttrs.inputType = SynGuiInputHandler.numericInput
                ? InputType.TYPE_CLASS_NUMBER | InputType.TYPE_NUMBER_FLAG_DECIMAL | InputType.TYPE_NUMBER_FLAG_SIGNED
                : InputType.TYPE_CLASS_TEXT;
        outAttrs.imeOptions = EditorInfo.IME_FLAG_NO_FULLSCREEN;
        outAttrs.initialSelStart = cursorPos;
        outAttrs.initialSelEnd = cursorPos;
        return new SynGuiInputConnection(this);
    }
}

/**
 * Custom InputConnection — receives individual IME operations.
 * Properly tracks composing region to avoid double input.
 * Events queued for native polling (see also SynGuiInputHandler.WheelCallback):
 *   "C:text" — final text to insert at cursor (after removing composing region)
 *   "D:before,after" — delete surrounding text
 *   "K:enter" — Enter key
 */
class SynGuiInputConnection extends BaseInputConnection {
    private final SynGuiInputView view;

    SynGuiInputConnection(SynGuiInputView view) {
        super(view, true);
        this.view = view;
    }

    @Override
    public CharSequence getTextBeforeCursor(int n, int flags) {
        int pos = Math.min(view.cursorPos, view.currentText.length());
        int start = Math.max(0, pos - n);
        return view.currentText.substring(start, pos);
    }

    @Override
    public CharSequence getTextAfterCursor(int n, int flags) {
        int pos = Math.min(view.cursorPos, view.currentText.length());
        int end = Math.min(view.currentText.length(), pos + n);
        return view.currentText.substring(pos, end);
    }

    @Override
    public CharSequence getSelectedText(int flags) {
        return "";
    }

    /** Remove current composing region from internal state (no event emitted). */
    private void removeComposingRegion() {
        if (view.composingStart >= 0 && view.composingEnd > view.composingStart) {
            int start = Math.min(view.composingStart, view.currentText.length());
            int end = Math.min(view.composingEnd, view.currentText.length());
            view.currentText = view.currentText.substring(0, start) + view.currentText.substring(end);
            view.cursorPos = start;
            view.composingStart = -1;
            view.composingEnd = -1;
        }
    }

    @Override
    public boolean setComposingText(CharSequence text, int newCursorPosition) {
        // Remove previous composing text first (no event — it was provisional)
        removeComposingRegion();

        String t = text.toString();
        if (t.isEmpty()) {
            // Composing cleared
            return true;
        }

        // Insert composing text at cursor
        int pos = Math.min(view.cursorPos, view.currentText.length());
        view.currentText = view.currentText.substring(0, pos) + t + view.currentText.substring(pos);
        view.composingStart = pos;
        view.composingEnd = pos + t.length();
        view.cursorPos = view.composingEnd;

        // Send composing text as tentative input — native side shows it
        SynGuiInputHandler.events.add("S:" + t);
        return true;
    }

    @Override
    public boolean finishComposingText() {
        // Composing text becomes final — already inserted, just clear composing markers
        if (view.composingStart >= 0) {
            view.composingStart = -1;
            view.composingEnd = -1;
            SynGuiInputHandler.events.add("F:");
        }
        return true;
    }

    @Override
    public boolean commitText(CharSequence text, int newCursorPosition) {
        // Remove composing region first (it was provisional)
        removeComposingRegion();

        String t = text.toString();
        int pos = Math.min(view.cursorPos, view.currentText.length());
        view.currentText = view.currentText.substring(0, pos) + t + view.currentText.substring(pos);
        view.cursorPos = pos + t.length();

        // Send final committed text
        SynGuiInputHandler.events.add("C:" + t);
        return true;
    }

    @Override
    public boolean deleteSurroundingText(int beforeLength, int afterLength) {
        // Clear composing first
        removeComposingRegion();

        int pos = Math.min(view.cursorPos, view.currentText.length());
        int delStart = Math.max(0, pos - beforeLength);
        int delEnd = Math.min(view.currentText.length(), pos + afterLength);
        view.currentText = view.currentText.substring(0, delStart) + view.currentText.substring(delEnd);
        view.cursorPos = delStart;

        SynGuiInputHandler.events.add("D:" + beforeLength + "," + afterLength);
        return true;
    }

    @Override
    public boolean sendKeyEvent(KeyEvent event) {
        if (event.getAction() == KeyEvent.ACTION_DOWN) {
            if (event.getKeyCode() == KeyEvent.KEYCODE_DEL) {
                if (view.composingStart >= 0) {
                    // Backspace within composing — remove last composing char
                    removeComposingRegion();
                    SynGuiInputHandler.events.add("R:");  // reset composing in native
                } else {
                    int pos = Math.min(view.cursorPos, view.currentText.length());
                    if (pos > 0) {
                        view.currentText = view.currentText.substring(0, pos - 1)
                                + view.currentText.substring(pos);
                        view.cursorPos = pos - 1;
                    }
                    SynGuiInputHandler.events.add("D:1,0");
                }
            } else if (event.getKeyCode() == KeyEvent.KEYCODE_FORWARD_DEL) {
                removeComposingRegion();
                int pos = Math.min(view.cursorPos, view.currentText.length());
                if (pos < view.currentText.length()) {
                    view.currentText = view.currentText.substring(0, pos)
                            + view.currentText.substring(pos + 1);
                }
                SynGuiInputHandler.events.add("D:0,1");
            } else if (event.getKeyCode() == KeyEvent.KEYCODE_ENTER) {
                removeComposingRegion();
                SynGuiInputHandler.events.add("K:enter");
            } else {
                // Цифровая клавиатура (и часть обычных) шлёт символы клавишами
                // (KEYCODE_0…9, точка, запятая, минус), а не commitText.
                int ch = event.getUnicodeChar(event.getMetaState());
                if (ch == 0) {
                    // клавиши цифрового блока без NumLock символа не дают
                    switch (event.getKeyCode()) {
                        case KeyEvent.KEYCODE_PERIOD: case KeyEvent.KEYCODE_NUMPAD_DOT: ch = '.'; break;
                        case KeyEvent.KEYCODE_COMMA: case KeyEvent.KEYCODE_NUMPAD_COMMA: ch = ','; break;
                        case KeyEvent.KEYCODE_MINUS: case KeyEvent.KEYCODE_NUMPAD_SUBTRACT: ch = '-'; break;
                        case KeyEvent.KEYCODE_PLUS: case KeyEvent.KEYCODE_NUMPAD_ADD: ch = '+'; break;
                        default:
                            if (event.getKeyCode() >= KeyEvent.KEYCODE_NUMPAD_0 && event.getKeyCode() <= KeyEvent.KEYCODE_NUMPAD_9) {
                                ch = '0' + (event.getKeyCode() - KeyEvent.KEYCODE_NUMPAD_0);
                            }
                    }
                }
                if (ch != 0 && (ch & KeyCharacterMap.COMBINING_ACCENT) == 0) {
                    // Набранное «составлением» (клавиша «.-» цифровой
                    // клавиатуры ставит точку так, перебирая «.» и «-»)
                    // остаётся: следующий символ его закрепляет, а не стирает.
                    finishComposingText();
                    commitText(new String(Character.toChars(ch)), 1);
                }
            }
        }
        return true;
    }

    @Override
    public boolean setSelection(int start, int end) {
        view.cursorPos = start;
        return true;
    }
}
