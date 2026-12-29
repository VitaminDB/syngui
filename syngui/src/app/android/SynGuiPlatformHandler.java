package syngui.android;

import android.app.Activity;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.IntentFilter;
import android.content.pm.PackageInfo;
import android.content.pm.PackageInstaller;
import android.content.pm.PackageManager;
import android.provider.Settings;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.net.nsd.NsdManager;
import android.net.nsd.NsdServiceInfo;
import android.os.Build;
import java.net.InetAddress;
import java.net.NetworkInterface;
import java.util.Enumeration;
import java.util.HashSet;
import java.util.Set;
import android.os.ext.SdkExtensions;
import android.media.MediaScannerConnection;
import android.provider.DocumentsContract;
import android.provider.MediaStore;
import android.os.Environment;
import android.provider.OpenableColumns;
import android.util.Log;
import android.webkit.MimeTypeMap;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.lang.reflect.InvocationHandler;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.lang.reflect.Proxy;
import java.util.concurrent.atomic.AtomicInteger;

/**
 * Платформенные службы для syngui::platform: выбор фото/видео системным
 * пикером, «Поделиться» (ACTION_SEND + chooser) и открытие файла (ACTION_VIEW).
 *
 * Класс живёт в in-memory DEX фреймворка, поэтому не может быть ни Activity,
 * ни Fragment (система не найдёт его при пересоздании). Результат активити
 * берётся через ActivityResultRegistry самой GameActivity (это
 * AppCompatActivity → ComponentActivity); androidx-классы видны через
 * родительский загрузчик, но вызываются рефлексией — dex собирается только
 * против android.jar. Результат уходит в Rust нативным методом
 * {@link #nativeOnPicked}, его регистрирует Rust (RegisterNatives).
 */
public class SynGuiPlatformHandler {
    private static final String TAG = "syngui";
    private static Activity sActivity;
    private static final AtomicInteger sSeq = new AtomicInteger();

    /** path == null && error == null — пользователь отменил выбор. */
    static native void nativeOnPicked(long id, String path, String name, String mime, String error);

    /** Итог installPackage: status — INSTALL_* ниже, message — текст ошибки или null. */
    static native void nativeOnInstalled(long id, int status, String message);

    static final int INSTALL_OK = 0;
    static final int INSTALL_CANCELLED = 1;
    static final int INSTALL_FAILED = 2;
    static final int INSTALL_NOT_ALLOWED = 3;

    public static void register(Activity activity) {
        sActivity = activity;
    }

    private interface ResultHandler {
        void onResult(int resultCode, Intent data);
    }

    // ── Выбор медиа ──────────────────────────────────────────────────────

    /** kind: 0 — фото, 1 — видео, 2 — фото или видео. */
    public static void pickMedia(final long id, final int kind) {
        final Activity a = sActivity;
        if (a == null) {
            nativeOnPicked(id, null, null, null, "Activity ещё не готова");
            return;
        }
        a.runOnUiThread(() -> {
            try {
                launchPicker(a, id, kind);
            } catch (Throwable t) {
                Log.w(TAG, "pickMedia", t);
                nativeOnPicked(id, null, null, null, describe(t));
            }
        });
    }

    /** Несколько файлов сразу: пути и имена — через '\n', mime — "syngui/multi". */
    public static void pickMediaMulti(final long id, final int kind) {
        final Activity a = sActivity;
        if (a == null) {
            nativeOnPicked(id, null, null, null, "Activity ещё не готова");
            return;
        }
        a.runOnUiThread(() -> {
            try {
                ResultHandler handler = (code, data) -> onPickMultiResult(a, id, code, data);
                if (hasPhotoPicker()) {
                    try {
                        Intent i = pickerIntent(kind);
                        int max = 100;
                        try {
                            max = MediaStore.getPickImagesMaxLimit();
                        } catch (Throwable ignored) {
                        }
                        i.putExtra(MediaStore.EXTRA_PICK_IMAGES_MAX, max);
                        startForResult(a, i, handler);
                        return;
                    } catch (ActivityNotFoundException e) {
                        Log.i(TAG, "photo picker недоступен, ACTION_GET_CONTENT");
                    }
                }
                Intent i = getContentIntent(kind);
                i.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
                startForResult(a, i, handler);
            } catch (Throwable t) {
                Log.w(TAG, "pickMediaMulti", t);
                nativeOnPicked(id, null, null, null, describe(t));
            }
        });
    }

    private static void onPickMultiResult(final Activity a, final long id, int code, Intent data) {
        final java.util.ArrayList<Uri> uris = new java.util.ArrayList<>();
        if (code == Activity.RESULT_OK && data != null) {
            if (data.getClipData() != null) {
                for (int k = 0; k < data.getClipData().getItemCount(); k++) uris.add(data.getClipData().getItemAt(k).getUri());
            } else if (data.getData() != null) {
                uris.add(data.getData());
            }
        }
        if (uris.isEmpty()) {
            nativeOnPicked(id, null, null, null, null);
            return;
        }
        new Thread(() -> {
            try {
                StringBuilder paths = new StringBuilder();
                StringBuilder names = new StringBuilder();
                for (Uri u : uris) {
                    String[] r = copyOne(a, u);
                    if (paths.length() > 0) {
                        paths.append('\n');
                        names.append('\n');
                    }
                    paths.append(r[0]);
                    names.append(r[1]);
                }
                nativeOnPicked(id, paths.toString(), names.toString(), "syngui/multi", null);
            } catch (Throwable t) {
                Log.w(TAG, "copy picked", t);
                nativeOnPicked(id, null, null, null, describe(t));
            }
        }, "syngui-pick-copy").start();
    }

    private static boolean hasPhotoPicker() {
        if (Build.VERSION.SDK_INT >= 33) return true;
        // Android 11–12: системный пикер приходит обновлением через Play (SDK extension R ≥ 2).
        try {
            return SdkExtensions.getExtensionVersion(Build.VERSION_CODES.R) >= 2;
        } catch (Throwable t) {
            return false;
        }
    }

    private static Intent pickerIntent(int kind) {
        Intent i = new Intent(MediaStore.ACTION_PICK_IMAGES);
        if (kind == 0) i.setType("image/*");
        else if (kind == 1) i.setType("video/*");
        return i;
    }

    private static Intent getContentIntent(int kind) {
        Intent i = new Intent(Intent.ACTION_GET_CONTENT);
        i.addCategory(Intent.CATEGORY_OPENABLE);
        if (kind == 0) {
            i.setType("image/*");
        } else if (kind == 1) {
            i.setType("video/*");
        } else {
            i.setType("*/*");
            i.putExtra(Intent.EXTRA_MIME_TYPES, new String[] {"image/*", "video/*"});
        }
        return i;
    }

    private static void launchPicker(final Activity a, final long id, final int kind) throws Exception {
        ResultHandler handler = (code, data) -> onPickResult(a, id, code, data);
        if (hasPhotoPicker()) {
            try {
                startForResult(a, pickerIntent(kind), handler);
                return;
            } catch (ActivityNotFoundException e) {
                Log.i(TAG, "photo picker недоступен, ACTION_GET_CONTENT");
            }
        }
        startForResult(a, getContentIntent(kind), handler);
    }

    private static void onPickResult(final Activity a, final long id, int code, Intent data) {
        Uri uri = null;
        if (code == Activity.RESULT_OK && data != null) {
            uri = data.getData();
            if (uri == null && data.getClipData() != null && data.getClipData().getItemCount() > 0) {
                uri = data.getClipData().getItemAt(0).getUri();
            }
        }
        if (uri == null) {
            nativeOnPicked(id, null, null, null, null);
            return;
        }
        final Uri src = uri;
        // Копирование видео может занять секунды — не на UI-потоке.
        new Thread(() -> {
            try {
                copyToCache(a, id, src);
            } catch (Throwable t) {
                Log.w(TAG, "copy picked", t);
                nativeOnPicked(id, null, null, null, describe(t));
            }
        }, "syngui-pick-copy").start();
    }

    private static void copyToCache(Activity a, long id, Uri uri) throws Exception {
        String[] r = copyOne(a, uri);
        nativeOnPicked(id, r[0], r[1], r[2], null);
    }

    /** Копия выбранного файла в кэш: {путь, имя, mime}. */
    private static String[] copyOne(Activity a, Uri uri) throws Exception {
        ContentResolver cr = a.getContentResolver();
        String mime = cr.getType(uri);
        String name = null;
        try (Cursor c = cr.query(uri, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst()) name = c.getString(0);
        } catch (Throwable ignored) {
        }
        if (name == null || name.isEmpty()) {
            String seg = uri.getLastPathSegment();
            name = seg != null ? seg : "file";
            String ext = mime != null ? MimeTypeMap.getSingleton().getExtensionFromMimeType(mime) : null;
            if (ext != null && !name.contains(".")) name = name + "." + ext;
        }
        if (mime == null) mime = mimeFor(name);
        String safe = name.replace('/', '_').replace('\\', '_');
        File dir = new File(a.getCacheDir(), "syngui-picked");
        dir.mkdirs();
        File out = new File(dir, System.currentTimeMillis() + "-" + sSeq.incrementAndGet() + "-" + safe);
        try (InputStream in = cr.openInputStream(uri);
             OutputStream os = new FileOutputStream(out)) {
            if (in == null) throw new java.io.IOException("openInputStream вернул null");
            copy(in, os);
        }
        if (needsTranscode(out, mime)) {
            try {
                File jpg = transcodeToJpeg(out);
                out.delete();
                out = jpg;
                mime = "image/jpeg";
                int dot = name.lastIndexOf('.');
                name = (dot > 0 ? name.substring(0, dot) : name) + ".jpg";
            } catch (Throwable t) {
                Log.w(TAG, "перекодирование в JPEG не удалось, отдаю исходник", t);
            }
        }
        return new String[] {out.getAbsolutePath(), name, mime};
    }

    /**
     * HEIC/HEIF/AVIF (так по умолчанию снимают Samsung и Pixel) отдаются
     * JPEG-ом: такой файл примут любые приложения при «Поделиться» и сборки
     * syngui на ПК без фичи `heif`. Показ от этого не зависит — ImageStore
     * декодирует HEIF/AVIF сам (здесь — системным ImageDecoder), а EXIF-поворот
     * JPEG учитывает, поэтому JPEG отдаётся как есть, без потери качества.
     */
    private static boolean needsTranscode(File f, String mime) {
        if (mime == null) return false;
        switch (mime) {
            case "image/heic":
            case "image/heif":
            case "image/heic-sequence":
            case "image/heif-sequence":
            case "image/avif":
                return true;
            default:
                return false;
        }
    }

    private static File transcodeToJpeg(File src) throws Exception {
        // ImageDecoder сам применяет EXIF-ориентацию.
        android.graphics.Bitmap bmp = android.graphics.ImageDecoder.decodeBitmap(
                android.graphics.ImageDecoder.createSource(src),
                (decoder, info, source) -> decoder.setAllocator(android.graphics.ImageDecoder.ALLOCATOR_SOFTWARE));
        String base = src.getName();
        int dot = base.lastIndexOf('.');
        File out = new File(src.getParentFile(), (dot > 0 ? base.substring(0, dot) : base) + ".jpg");
        try (OutputStream os = new FileOutputStream(out)) {
            if (!bmp.compress(android.graphics.Bitmap.CompressFormat.JPEG, 92, os)) {
                throw new java.io.IOException("Bitmap.compress вернул false");
            }
        } finally {
            bmp.recycle();
        }
        return out;
    }

    // ── ActivityResultRegistry через рефлексию ───────────────────────────

    private static void startForResult(Activity a, Intent intent, final ResultHandler handler) throws Exception {
        ClassLoader cl = a.getClassLoader();
        Object registry;
        try {
            registry = a.getClass().getMethod("getActivityResultRegistry").invoke(a);
        } catch (NoSuchMethodException e) {
            throw new IllegalStateException("Activity без ActivityResultRegistry (нужна ComponentActivity)");
        }
        Class<?> contractBase = Class.forName("androidx.activity.result.contract.ActivityResultContract", true, cl);
        Class<?> contractCls = Class.forName(
                "androidx.activity.result.contract.ActivityResultContracts$StartActivityForResult", true, cl);
        Class<?> cbIface = Class.forName("androidx.activity.result.ActivityResultCallback", true, cl);
        Object contract = contractCls.getConstructor().newInstance();
        final Object[] launcher = new Object[1];
        InvocationHandler ih = (proxy, m, args) -> {
            switch (m.getName()) {
                case "onActivityResult": {
                    Object r = args[0];
                    int code = (Integer) r.getClass().getMethod("getResultCode").invoke(r);
                    Intent data = (Intent) r.getClass().getMethod("getData").invoke(r);
                    try {
                        if (launcher[0] != null) launcher[0].getClass().getMethod("unregister").invoke(launcher[0]);
                    } catch (Throwable ignored) {
                    }
                    handler.onResult(code, data);
                    return null;
                }
                case "hashCode":
                    return System.identityHashCode(proxy);
                case "equals":
                    return proxy == args[0];
                case "toString":
                    return "SynGuiResultCallback";
                default:
                    return null;
            }
        };
        Object cb = Proxy.newProxyInstance(cl, new Class<?>[] {cbIface}, ih);
        String key = "syngui-result-" + sSeq.incrementAndGet();
        Method reg = registry.getClass().getMethod("register", String.class, contractBase, cbIface);
        launcher[0] = reg.invoke(registry, key, contract, cb);
        try {
            launcher[0].getClass().getMethod("launch", Object.class).invoke(launcher[0], intent);
        } catch (InvocationTargetException e) {
            try {
                launcher[0].getClass().getMethod("unregister").invoke(launcher[0]);
            } catch (Throwable ignored) {
            }
            Throwable cause = e.getCause();
            if (cause instanceof Exception) throw (Exception) cause;
            throw e;
        }
    }

    // ── Общая память: доступ ко всем файлам и выбор папки ────────────────

    /** Есть ли доступ ко всем файлам общей памяти (MANAGE_EXTERNAL_STORAGE). */
    public static boolean hasAllFilesAccess() {
        return Environment.isExternalStorageManager();
    }

    /** Открыть системный экран «Доступ ко всем файлам» для этого приложения. null — открыт. */
    public static String requestAllFilesAccess() {
        final Activity a = sActivity;
        if (a == null) return "Activity ещё не готова";
        if (Environment.isExternalStorageManager()) return null;
        try {
            Intent i = new Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
                    Uri.parse("package:" + a.getPackageName()));
            a.runOnUiThread(() -> {
                try {
                    a.startActivity(i);
                } catch (ActivityNotFoundException e) {
                    a.startActivity(new Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION));
                }
            });
            return null;
        } catch (Throwable t) {
            return describe(t);
        }
    }

    /** Выбор папки (системный выбор дерева документов) → путь в файловой системе. */
    public static void pickFolder(final long id) {
        final Activity a = sActivity;
        if (a == null) {
            nativeOnPicked(id, null, null, null, "Activity ещё не готова");
            return;
        }
        a.runOnUiThread(() -> {
            try {
                Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
                startForResult(a, i, (code, data) -> {
                    if (code != Activity.RESULT_OK || data == null || data.getData() == null) {
                        nativeOnPicked(id, null, null, null, null);
                        return;
                    }
                    String path = treeToPath(data.getData());
                    if (path == null) {
                        nativeOnPicked(id, null, null, null, "папка не в общей памяти: " + data.getData());
                    } else {
                        nativeOnPicked(id, path, new File(path).getName(), "inode/directory", null);
                    }
                });
            } catch (Throwable t) {
                nativeOnPicked(id, null, null, null, describe(t));
            }
        });
    }

    /** Внести файл общей памяти в медиатеку (галерея, музыка): MediaScanner. null — отправлено. */
    public static String addToGallery(String path) {
        final Activity a = sActivity;
        if (a == null) return "Activity ещё не готова";
        try {
            MediaScannerConnection.scanFile(a.getApplicationContext(), new String[] {path}, null,
                    (p, uri) -> Log.i(TAG, "медиатека: " + p + " → " + uri));
            return null;
        } catch (Throwable t) {
            return describe(t);
        }
    }

    /** content://…externalstorage…/tree/primary:data/x → /storage/emulated/0/data/x. */
    private static String treeToPath(Uri tree) {
        if (!"com.android.externalstorage.documents".equals(tree.getAuthority())) return null;
        String doc = DocumentsContract.getTreeDocumentId(tree);
        int c = doc.indexOf(':');
        if (c < 0) return null;
        String vol = doc.substring(0, c), rel = doc.substring(c + 1);
        String root = "primary".equalsIgnoreCase(vol)
                ? Environment.getExternalStorageDirectory().getAbsolutePath()
                : "/storage/" + vol;
        return rel.isEmpty() ? root : root + "/" + rel;
    }

    // ── Поделиться / открыть ─────────────────────────────────────────────

    /** null — успешно, иначе текст ошибки. */
    public static String shareText(String title, String text) {
        Activity a = sActivity;
        if (a == null) return "Activity ещё не готова";
        try {
            Intent send = new Intent(Intent.ACTION_SEND);
            send.setType("text/plain");
            send.putExtra(Intent.EXTRA_TEXT, text);
            if (title != null && !title.isEmpty()) {
                send.putExtra(Intent.EXTRA_SUBJECT, title);
                send.putExtra(Intent.EXTRA_TITLE, title);
            }
            a.startActivity(Intent.createChooser(send, title));
            return null;
        } catch (Throwable t) {
            Log.w(TAG, "shareText", t);
            return describe(t);
        }
    }

    public static String shareFile(String path, String mime, String title) {
        Activity a = sActivity;
        if (a == null) return "Activity ещё не готова";
        try {
            File f = new File(path);
            if (!f.isFile()) return "нет файла: " + path;
            if (mime == null || mime.isEmpty()) mime = mimeFor(f.getName());
            Uri uri = contentUri(a, f, mime);
            Intent send = new Intent(Intent.ACTION_SEND);
            send.setType(mime);
            send.putExtra(Intent.EXTRA_STREAM, uri);
            if (title != null && !title.isEmpty()) {
                send.putExtra(Intent.EXTRA_SUBJECT, title);
                send.putExtra(Intent.EXTRA_TITLE, title);
            }
            send.setClipData(ClipData.newRawUri(f.getName(), uri));
            send.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
            Intent chooser = Intent.createChooser(send, title);
            chooser.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
            a.startActivity(chooser);
            return null;
        } catch (Throwable t) {
            Log.w(TAG, "shareFile", t);
            return describe(t);
        }
    }

    /** Открыть ссылку (https:, mailto:, tel:, …) — WhatsApp, браузер и т.п. */
    public static String openUrl(String url) {
        Activity a = sActivity;
        if (a == null) return "Activity ещё не готова";
        try {
            Intent view = new Intent(Intent.ACTION_VIEW, Uri.parse(url));
            view.addCategory(Intent.CATEGORY_BROWSABLE);
            a.startActivity(view);
            return null;
        } catch (ActivityNotFoundException e) {
            return "нет приложения для ссылки: " + url;
        } catch (Throwable t) {
            Log.w(TAG, "openUrl", t);
            return describe(t);
        }
    }

    // ── Установка APK ────────────────────────────────────────────────────

    private static final String INSTALL_ACTION = "syngui.android.INSTALL_STATUS";

    /**
     * Установить APK (в том числе обновить само приложение) через
     * PackageInstaller. Нужен REQUEST_INSTALL_PACKAGES в манифесте; если
     * пользователь ещё не разрешил приложению ставить пакеты, открываются
     * настройки «Установка неизвестных приложений», и после возврата
     * установка продолжается сама. Подтверждение установки система
     * показывает всегда. При обновлении себя процесс завершается системой
     * сразу после установки — колбэк успеха тогда не придёт.
     */
    public static void installPackage(final long id, final String path) {
        final Activity a = sActivity;
        if (a == null) {
            nativeOnInstalled(id, INSTALL_FAILED, "Activity ещё не готова");
            return;
        }
        a.runOnUiThread(() -> {
            try {
                File f = new File(path);
                if (!f.isFile()) {
                    nativeOnInstalled(id, INSTALL_FAILED, "нет файла: " + path);
                    return;
                }
                if (!declaresPermission(a, "android.permission.REQUEST_INSTALL_PACKAGES")) {
                    nativeOnInstalled(id, INSTALL_FAILED,
                            "в манифесте нет android.permission.REQUEST_INSTALL_PACKAGES");
                    return;
                }
                PackageManager pm = a.getPackageManager();
                if (pm.canRequestPackageInstalls()) {
                    startSession(a, id, f);
                    return;
                }
                Intent settings = new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                        Uri.parse("package:" + a.getPackageName()));
                startForResult(a, settings, (code, data) -> {
                    if (a.getPackageManager().canRequestPackageInstalls()) {
                        try {
                            startSession(a, id, f);
                        } catch (Throwable t) {
                            Log.w(TAG, "installPackage", t);
                            nativeOnInstalled(id, INSTALL_FAILED, describe(t));
                        }
                    } else {
                        nativeOnInstalled(id, INSTALL_NOT_ALLOWED, null);
                    }
                });
            } catch (Throwable t) {
                Log.w(TAG, "installPackage", t);
                nativeOnInstalled(id, INSTALL_FAILED, describe(t));
            }
        });
    }

    @SuppressWarnings("deprecation")
    private static Intent legacyIntentExtra(Intent intent) {
        return intent.getParcelableExtra(Intent.EXTRA_INTENT);
    }

    private static boolean declaresPermission(Context ctx, String perm) {
        try {
            PackageInfo pi = ctx.getPackageManager()
                    .getPackageInfo(ctx.getPackageName(), PackageManager.GET_PERMISSIONS);
            if (pi.requestedPermissions == null) return false;
            for (String p : pi.requestedPermissions) if (perm.equals(p)) return true;
        } catch (Throwable t) {
            Log.w(TAG, "declaresPermission", t);
        }
        return false;
    }

    /** Сессия PackageInstaller: копия APK — в фоне, итог — широковещательным интентом. */
    private static void startSession(final Activity a, final long id, final File f) {
        new Thread(() -> {
            PackageInstaller.Session session = null;
            try {
                PackageInstaller pi = a.getPackageManager().getPackageInstaller();
                PackageInstaller.SessionParams params =
                        new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL);
                params.setSize(f.length());
                if (Build.VERSION.SDK_INT >= 31) {
                    params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED);
                }
                final int sid = pi.createSession(params);
                session = pi.openSession(sid);
                try (InputStream in = new FileInputStream(f);
                     OutputStream os = session.openWrite("base.apk", 0, f.length())) {
                    copy(in, os);
                    session.fsync(os);
                }
                final String action = INSTALL_ACTION + "." + sid;
                BroadcastReceiver receiver = new BroadcastReceiver() {
                    @Override
                    public void onReceive(Context ctx, Intent intent) {
                        int status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS,
                                PackageInstaller.STATUS_FAILURE);
                        if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
                            Intent confirm = Build.VERSION.SDK_INT >= 33
                                    ? intent.getParcelableExtra(Intent.EXTRA_INTENT, Intent.class)
                                    : legacyIntentExtra(intent);
                            if (confirm != null) {
                                try {
                                    confirm.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                                    a.startActivity(confirm);
                                    return;
                                } catch (Throwable t) {
                                    Log.w(TAG, "install confirm", t);
                                }
                            }
                            status = PackageInstaller.STATUS_FAILURE;
                        }
                        try {
                            a.getApplicationContext().unregisterReceiver(this);
                        } catch (Throwable ignored) {
                        }
                        if (status == PackageInstaller.STATUS_SUCCESS) {
                            nativeOnInstalled(id, INSTALL_OK, null);
                        } else if (status == PackageInstaller.STATUS_FAILURE_ABORTED) {
                            nativeOnInstalled(id, INSTALL_CANCELLED, null);
                        } else {
                            String msg = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE);
                            nativeOnInstalled(id, INSTALL_FAILED,
                                    "установка не удалась (" + status + ")" + (msg != null ? ": " + msg : ""));
                        }
                    }
                };
                Context app = a.getApplicationContext();
                IntentFilter filter = new IntentFilter(action);
                if (Build.VERSION.SDK_INT >= 33) {
                    app.registerReceiver(receiver, filter, Context.RECEIVER_NOT_EXPORTED);
                } else {
                    app.registerReceiver(receiver, filter);
                }
                Intent status = new Intent(action).setPackage(a.getPackageName());
                PendingIntent pending = PendingIntent.getBroadcast(app, sid, status,
                        PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_MUTABLE);
                session.commit(pending.getIntentSender());
                session.close();
                session = null;
            } catch (Throwable t) {
                Log.w(TAG, "install session", t);
                if (session != null) {
                    try {
                        session.abandon();
                    } catch (Throwable ignored) {
                    }
                }
                nativeOnInstalled(id, INSTALL_FAILED, describe(t));
            }
        }, "syngui-install").start();
    }

    // ── Системные панели ─────────────────────────────────────────────────

    /**
     * Цвет статус-бара и навигационной панели и светлые/тёмные значки на них.
     * С Android 15 (targetSdk 35) окно рисуется под панелями, и цвет задаёт
     * сама подложка syngui; setStatusBarColor/setNavigationBarColor нужны
     * для Android 11–14. lightIcons — светлые значки (для тёмного фона).
     */
    @SuppressWarnings("deprecation")
    public static String setSystemBars(final int argb, final boolean lightIcons) {
        final Activity a = sActivity;
        if (a == null) return "Activity ещё не готова";
        a.runOnUiThread(() -> {
            try {
                android.view.Window w = a.getWindow();
                if (Build.VERSION.SDK_INT < 35) {
                    w.addFlags(android.view.WindowManager.LayoutParams.FLAG_DRAWS_SYSTEM_BAR_BACKGROUNDS);
                    w.setStatusBarColor(argb);
                    w.setNavigationBarColor(argb);
                }
                // Без полупрозрачной «защитной» подложки под жестовой панелью.
                w.setNavigationBarContrastEnforced(false);
                w.setStatusBarContrastEnforced(false);
                android.view.WindowInsetsController c = w.getInsetsController();
                if (c != null) {
                    int mask = android.view.WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS
                            | android.view.WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
                    c.setSystemBarsAppearance(lightIcons ? 0 : mask, mask);
                }
            } catch (Throwable t) {
                Log.w(TAG, "setSystemBars", t);
            }
        });
        return null;
    }

    /**
     * Полноэкранный режим: прятать строку состояния и панель навигации (появляются
     * по свайпу от края и прячутся сами), окно — под вырезом камеры. false —
     * вернуть панели. minSdk 30: WindowInsetsController есть всегда.
     */
    public static String setFullscreen(final boolean on) {
        final Activity a = sActivity;
        if (a == null) return "Activity ещё не готова";
        a.runOnUiThread(() -> {
            try {
                android.view.Window w = a.getWindow();
                android.view.WindowManager.LayoutParams lp = w.getAttributes();
                lp.layoutInDisplayCutoutMode = android.view.WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
                w.setAttributes(lp);
                w.setDecorFitsSystemWindows(false);
                android.view.WindowInsetsController c = w.getInsetsController();
                if (c == null) return;
                int bars = android.view.WindowInsets.Type.systemBars();
                if (on) {
                    c.setSystemBarsBehavior(android.view.WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
                    c.hide(bars);
                } else {
                    c.show(bars);
                }
            } catch (Throwable t) {
                Log.w(TAG, "setFullscreen", t);
            }
        });
        return null;
    }

    public static String openPath(String path) {
        Activity a = sActivity;
        if (a == null) return "Activity ещё не готова";
        try {
            File f = new File(path);
            if (!f.exists()) return "нет файла: " + path;
            String mime = mimeFor(f.getName());
            Uri uri = contentUri(a, f, mime);
            Intent view = new Intent(Intent.ACTION_VIEW);
            view.setDataAndType(uri, mime);
            view.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
            a.startActivity(view);
            return null;
        } catch (ActivityNotFoundException e) {
            return "нет приложения для открытия файла";
        } catch (Throwable t) {
            Log.w(TAG, "openPath", t);
            return describe(t);
        }
    }

    /**
     * content:// для своего файла. Основной путь — FileProvider из манифеста
     * приложения (authority «пакет.syngui.files», см. docs). Если провайдера нет
     * или файл вне его корней — копия в MediaStore Downloads (без разрешений
     * на API 29+), её URI выдаётся любому приложению.
     */
    private static Uri contentUri(Context ctx, File f, String mime) throws Exception {
        try {
            Class<?> fp = Class.forName("androidx.core.content.FileProvider", true, ctx.getClassLoader());
            Method m = fp.getMethod("getUriForFile", Context.class, String.class, File.class);
            return (Uri) m.invoke(null, ctx, ctx.getPackageName() + ".syngui.files", f);
        } catch (Throwable t) {
            Log.i(TAG, "FileProvider недоступен (" + describe(t) + "), копия в Downloads");
        }
        ContentValues v = new ContentValues();
        v.put(MediaStore.MediaColumns.DISPLAY_NAME, f.getName());
        v.put(MediaStore.MediaColumns.MIME_TYPE, mime);
        v.put(MediaStore.MediaColumns.RELATIVE_PATH, "Download");
        ContentResolver cr = ctx.getContentResolver();
        Uri uri = cr.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, v);
        if (uri == null) throw new java.io.IOException("MediaStore.insert вернул null");
        try (InputStream in = new FileInputStream(f); OutputStream os = cr.openOutputStream(uri)) {
            if (os == null) throw new java.io.IOException("openOutputStream вернул null");
            copy(in, os);
        }
        return uri;
    }

    // ── Декодирование картинок ───────────────────────────────────────────

    /**
     * HEIF/HEIC (API 28+) и AVIF (API 31+) системным ImageDecoder → RGBA8
     * построчно, для ImageStore syngui (на Android libheif не тянем).
     * Поворот (irot/imir, EXIF) ImageDecoder применяет сам, цвет приводится
     * к sRGB, 10-битные картинки — к ARGB_8888. maxSide > 0 — большая
     * сторона уменьшается до него ещё при декодировании.
     * info[0..2] — ширина, высота, 1 если альфа умножена. Ошибка — null и
     * текст в error[0].
     */
    public static byte[] decodeRgba(byte[] data, final int maxSide, int[] info, String[] error) {
        android.graphics.Bitmap bmp;
        try {
            bmp = decodeBitmap(data, maxSide);
        } catch (Throwable t) {
            error[0] = describe(t);
            return null;
        }
        try {
            if (bmp.getConfig() != android.graphics.Bitmap.Config.ARGB_8888) {
                android.graphics.Bitmap c = bmp.copy(android.graphics.Bitmap.Config.ARGB_8888, false);
                bmp.recycle();
                if (c == null) throw new IllegalStateException("нельзя привести к ARGB_8888");
                bmp = c;
            }
            int w = bmp.getWidth(), h = bmp.getHeight();
            // ARGB_8888 в памяти — байты R, G, B, A.
            java.nio.ByteBuffer buf = java.nio.ByteBuffer.allocate(w * h * 4);
            bmp.copyPixelsToBuffer(buf);
            info[0] = w;
            info[1] = h;
            info[2] = bmp.isPremultiplied() ? 1 : 0;
            bmp.recycle();
            return buf.array();
        } catch (Throwable t) {
            error[0] = describe(t);
            return null;
        }
    }

    private static android.graphics.Bitmap decodeBitmap(byte[] data, final int maxSide)
            throws java.io.IOException {
        android.graphics.ImageDecoder.Source src =
                android.graphics.ImageDecoder.createSource(java.nio.ByteBuffer.wrap(data));
        return android.graphics.ImageDecoder.decodeBitmap(src, (decoder, imgInfo, source) -> {
            decoder.setAllocator(android.graphics.ImageDecoder.ALLOCATOR_SOFTWARE);
            decoder.setUnpremultipliedRequired(true);
            decoder.setTargetColorSpace(
                    android.graphics.ColorSpace.get(android.graphics.ColorSpace.Named.SRGB));
            int w = imgInfo.getSize().getWidth(), h = imgInfo.getSize().getHeight();
            int big = Math.max(w, h);
            if (maxSide > 0 && big > maxSide) {
                float k = maxSide / (float) big;
                decoder.setTargetSize(Math.max(1, Math.round(w * k)), Math.max(1, Math.round(h * k)));
            }
        });
    }

    // ── Вспомогательное ──────────────────────────────────────────────────

    private static String mimeFor(String name) {
        int dot = name.lastIndexOf('.');
        if (dot >= 0) {
            String ext = name.substring(dot + 1).toLowerCase();
            String m = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext);
            if (m != null) return m;
        }
        return "application/octet-stream";
    }

    private static void copy(InputStream in, OutputStream os) throws java.io.IOException {
        byte[] buf = new byte[64 * 1024];
        int n;
        while ((n = in.read(buf)) > 0) os.write(buf, 0, n);
    }

    private static String describe(Throwable t) {
        if (t instanceof InvocationTargetException && t.getCause() != null) t = t.getCause();
        String msg = t.getMessage();
        return t.getClass().getSimpleName() + (msg != null ? ": " + msg : "");
    }

    private static volatile int sAdbPort = 0;
    private static volatile boolean sAdbDiscoveryStarted = false;
    private static NsdManager.DiscoveryListener sAdbDiscoveryListener;

    private static boolean isLoopbackPortOpen(int port) {
        if (port <= 0 || port > 65535) return false;
        try (java.net.Socket s = new java.net.Socket()) {
            s.connect(new java.net.InetSocketAddress("127.0.0.1", port), 120);
            return true;
        } catch (Throwable ignored) {
            return false;
        }
    }

    private static boolean tryEnableWirelessAdb() {
        Activity a = sActivity;
        if (a == null) return false;
        try {
            if (a.checkSelfPermission("android.permission.WRITE_SECURE_SETTINGS")
                    != PackageManager.PERMISSION_GRANTED) {
                return false;
            }
            ContentResolver cr = a.getContentResolver();
            if (Settings.Global.getInt(cr, "adb_wifi_enabled", 0) == 1) {
                return false;
            }
            Settings.Global.putInt(cr, "adb_wifi_enabled", 1);
            Log.i(TAG, "включил adb_wifi_enabled=1 через WRITE_SECURE_SETTINGS");
            return true;
        } catch (Throwable t) {
            Log.w(TAG, "tryEnableWirelessAdb", t);
            return false;
        }
    }

    public static int discoverAdbPort() {
        int cached = sAdbPort;
        if (cached > 0 && isLoopbackPortOpen(cached)) {
            return cached;
        }
        int propPort = readTcpAdbProp();
        if (propPort > 0 && isLoopbackPortOpen(propPort)) {
            sAdbPort = propPort;
            return propPort;
        }
        sAdbPort = 0;
        restartAdbDiscovery();
        for (int i = 0; i < 12; i++) {
            int found = sAdbPort;
            if (found > 0 && isLoopbackPortOpen(found)) {
                return found;
            }
            try {
                Thread.sleep(60);
            } catch (InterruptedException ignored) {
                break;
            }
        }
        if (sAdbPort <= 0 && tryEnableWirelessAdb()) {
            restartAdbDiscovery();
            for (int i = 0; i < 25; i++) {
                int found = sAdbPort;
                if (found > 0 && isLoopbackPortOpen(found)) {
                    return found;
                }
                try {
                    Thread.sleep(80);
                } catch (InterruptedException ignored) {
                    break;
                }
            }
        }
        return sAdbPort > 0 ? sAdbPort : propPort;
    }

    private static int readTcpAdbProp() {
        try {
            Class<?> sp = Class.forName("android.os.SystemProperties");
            Method get = sp.getMethod("get", String.class, String.class);
            String v = (String) get.invoke(null, "service.adb.tcp.port", "");
            if (v != null && !v.isEmpty()) {
                int p = Integer.parseInt(v.trim());
                if (p > 0 && p <= 65535) return p;
            }
        } catch (Throwable ignored) {
        }
        return 0;
    }

    private static Set<String> localIps() {
        Set<String> out = new HashSet<>();
        out.add("127.0.0.1");
        out.add("::1");
        try {
            Enumeration<NetworkInterface> ifs = NetworkInterface.getNetworkInterfaces();
            while (ifs != null && ifs.hasMoreElements()) {
                NetworkInterface nif = ifs.nextElement();
                Enumeration<InetAddress> addrs = nif.getInetAddresses();
                while (addrs.hasMoreElements()) {
                    String host = addrs.nextElement().getHostAddress();
                    if (host != null) {
                        int pct = host.indexOf('%');
                        if (pct >= 0) host = host.substring(0, pct);
                        out.add(host);
                    }
                }
            }
        } catch (Throwable ignored) {
        }
        return out;
    }

    private static synchronized void restartAdbDiscovery() {
        if (sActivity == null) return;
        try {
            final NsdManager nsd = (NsdManager) sActivity.getSystemService(Context.NSD_SERVICE);
            if (nsd == null) return;
            if (sAdbDiscoveryStarted && sAdbDiscoveryListener != null) {
                try {
                    nsd.stopServiceDiscovery(sAdbDiscoveryListener);
                } catch (Throwable ignored) {
                }
                sAdbDiscoveryStarted = false;
                sAdbDiscoveryListener = null;
            }
            sAdbDiscoveryStarted = true;
            sAdbDiscoveryListener = new NsdManager.DiscoveryListener() {
                @Override public void onDiscoveryStarted(String regType) {}
                @Override public void onDiscoveryStopped(String serviceType) { sAdbDiscoveryStarted = false; }
                @Override public void onStartDiscoveryFailed(String serviceType, int errorCode) { sAdbDiscoveryStarted = false; }
                @Override public void onStopDiscoveryFailed(String serviceType, int errorCode) { sAdbDiscoveryStarted = false; }
                @Override public void onServiceLost(NsdServiceInfo service) {
                    sAdbPort = 0;
                }
                @Override
                public void onServiceFound(NsdServiceInfo service) {
                    try {
                        nsd.resolveService(service, new NsdManager.ResolveListener() {
                            @Override public void onResolveFailed(NsdServiceInfo info, int err) {}
                            @Override
                            public void onServiceResolved(NsdServiceInfo info) {
                                int port = info.getPort();
                                InetAddress host = info.getHost();
                                if (port <= 0 || port > 65535) return;
                                if (host != null) {
                                    String addr = host.getHostAddress();
                                    if (addr != null) {
                                        int pct = addr.indexOf('%');
                                        if (pct >= 0) addr = addr.substring(0, pct);
                                        if (localIps().contains(addr)) {
                                            sAdbPort = port;
                                        }
                                    }
                                }
                            }
                        });
                    } catch (Throwable ignored) {
                    }
                }
            };
            nsd.discoverServices("_adb-tls-connect._tcp.", NsdManager.PROTOCOL_DNS_SD, sAdbDiscoveryListener);
        } catch (Throwable t) {
            sAdbDiscoveryStarted = false;
            Log.w(TAG, "discoverAdbPort", t);
        }
    }
}
