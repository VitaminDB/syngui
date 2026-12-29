package syngui.android;

import android.app.Activity;
import android.app.AlarmManager;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.PackageManager;
import android.content.res.Resources;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.LinearGradient;
import android.graphics.Paint;
import android.graphics.RectF;
import android.graphics.Shader;
import android.graphics.Typeface;
import android.graphics.drawable.Icon;
import android.os.Build;
import android.os.SystemClock;
import android.text.Html;
import android.view.View;
import android.widget.RemoteViews;
import java.util.concurrent.ConcurrentLinkedQueue;

public class SynGuiNotificationHandler {
    private static Activity sActivity;
    private static NotificationManager sManager;
    private static AlarmManager sAlarmManager;
    static final ConcurrentLinkedQueue<String> actionEvents = new ConcurrentLinkedQueue<>();

    private static final String ACTION_NOTIFICATION = "syngui.NOTIFICATION_ACTION";
    private static final String ACTION_ALARM = "syngui.ALARM_FIRE";

    public static void register(Activity activity) {
        sActivity = activity;
        sManager = (NotificationManager) activity.getSystemService(Context.NOTIFICATION_SERVICE);
        sAlarmManager = (AlarmManager) activity.getSystemService(Context.ALARM_SERVICE);

        // Register dynamic BroadcastReceiver for action buttons
        ActionReceiver receiver = new ActionReceiver();
        IntentFilter filter = new IntentFilter(ACTION_NOTIFICATION);
        if (Build.VERSION.SDK_INT >= 33) {
            activity.registerReceiver(receiver, filter, Context.RECEIVER_NOT_EXPORTED);
        } else {
            activity.registerReceiver(receiver, filter);
        }

        // Register alarm receiver
        AlarmReceiver alarmReceiver = new AlarmReceiver();
        IntentFilter alarmFilter = new IntentFilter(ACTION_ALARM);
        if (Build.VERSION.SDK_INT >= 33) {
            activity.registerReceiver(alarmReceiver, alarmFilter, Context.RECEIVER_NOT_EXPORTED);
        } else {
            activity.registerReceiver(alarmReceiver, alarmFilter);
        }
    }

    // ── Foreground-таймер (живой прогресс-бар) ───────────────────────────

    /**
     * Запустить/обновить foreground-сервис живого прогресс-бара обратного отсчёта.
     * Класс сервиса резолвится по имени через контекст активности, поэтому
     * работает из in-memory DEX (сервис лежит в базовом DEX APK).
     */
    public static void startForegroundTimer(String channelId, String title,
            long startMs, long deadlineMs, String readyText, String waitFmt) {
        if (sActivity == null) return;
        try {
            Intent i = new Intent();
            i.setClassName(sActivity, "syngui.android.SynGuiForegroundService");
            i.putExtra("action", "start");
            i.putExtra("channel", channelId);
            i.putExtra("title", title);
            i.putExtra("start", startMs);
            i.putExtra("deadline", deadlineMs);
            i.putExtra("ready_text", readyText);
            i.putExtra("wait_fmt", waitFmt);
            if (Build.VERSION.SDK_INT >= 26) {
                sActivity.startForegroundService(i);
            } else {
                sActivity.startService(i);
            }
        } catch (Throwable t) {
            // FGS недоступен — вызывающая сторона использует fallback.
        }
    }

    public static void stopForegroundTimer() {
        if (sActivity == null) return;
        try {
            Intent i = new Intent();
            i.setClassName(sActivity, "syngui.android.SynGuiForegroundService");
            i.putExtra("action", "stop");
            sActivity.startService(i);
        } catch (Throwable t) {
        }
    }

    // ── Channels ─────────────────────────────────────────────────────────

    public static void createChannel(String id, String name, String description, int importance) {
        if (sManager == null) return;
        NotificationChannel channel = new NotificationChannel(id, name, importance);
        channel.setDescription(description);
        if (importance >= NotificationManager.IMPORTANCE_HIGH) {
            channel.enableVibration(true);
            channel.setLockscreenVisibility(Notification.VISIBILITY_PUBLIC);
        }
        sManager.createNotificationChannel(channel);
    }

    public static void deleteChannel(String id) {
        if (sManager == null) return;
        sManager.deleteNotificationChannel(id);
    }

    // ── Basic notification ───────────────────────────────────────────────

    public static void notify(int id, String channelId, String title, String text,
                              String bigText, int priority, boolean autoCancel,
                              boolean ongoing, String[] actionLabels) {
        if (sActivity == null || sManager == null) return;

        int icon = sActivity.getApplicationInfo().icon;
        Notification.Builder builder = new Notification.Builder(sActivity, channelId)
                .setSmallIcon(icon)
                .setContentTitle(title)
                .setContentText(text)
                .setAutoCancel(autoCancel)
                .setOngoing(ongoing)
                .setContentIntent(getLaunchIntent(sActivity));

        if (bigText != null && !bigText.isEmpty()) {
            builder.setStyle(new Notification.BigTextStyle().bigText(bigText));
        }

        if (actionLabels != null) {
            for (int i = 0; i < actionLabels.length && i < 3; i++) {
                addActionButton(builder, id, i, actionLabels[i]);
            }
        }

        sManager.notify(id, builder.build());
    }

    public static void notifyRich(
            int id, String channelId, String title, String text,
            String bigTitle, String bigText, String subText, String summaryText,
            int accentArgb, String badgeText, boolean richHtml,
            String[] inboxLines, String groupKey,
            int priority, boolean autoCancel, boolean ongoing, String[] actionLabels) {
        if (sActivity == null || sManager == null) return;

        int icon = sActivity.getApplicationInfo().icon;
        Notification.Builder builder = new Notification.Builder(sActivity, channelId)
                .setSmallIcon(icon)
                .setContentTitle(title)
                .setContentText(text)
                .setAutoCancel(autoCancel)
                .setOngoing(ongoing)
                .setShowWhen(true)
                .setWhen(System.currentTimeMillis())
                .setVisibility(Notification.VISIBILITY_PUBLIC)
                .setContentIntent(getLaunchIntent(sActivity));

        if (subText != null && !subText.isEmpty()) {
            builder.setSubText(subText);
        }
        if (accentArgb != 0) {
            builder.setColor(accentArgb);
        }
        if (groupKey != null && !groupKey.isEmpty()) {
            builder.setGroup(groupKey);
        }
        if (!ongoing) {
            builder.setCategory(Notification.CATEGORY_MESSAGE);
        }

        boolean usedCustom = false;
        if (!ongoing && (inboxLines == null || inboxLines.length == 0)
                && bigText != null && !bigText.isEmpty()) {
            usedCustom = applyCustomCardViews(
                    builder, title, bigTitle, bigText, subText, summaryText,
                    accentArgb, badgeText, richHtml);
        }

        if (!usedCustom) {
            if (badgeText != null && !badgeText.isEmpty()) {
                int bg = accentArgb != 0 ? accentArgb : 0xFFEE5E48;
                Bitmap bmp = renderBadgeBitmap(badgeText, bg);
                if (bmp != null) {
                    builder.setLargeIcon(Icon.createWithBitmap(bmp));
                }
            }

            if (inboxLines != null && inboxLines.length > 0) {
                Notification.InboxStyle inbox = new Notification.InboxStyle();
                if (bigTitle != null && !bigTitle.isEmpty()) {
                    inbox.setBigContentTitle(bigTitle);
                }
                if (summaryText != null && !summaryText.isEmpty()) {
                    inbox.setSummaryText(summaryText);
                }
                for (String line : inboxLines) {
                    if (line != null) {
                        inbox.addLine(richHtml ? fromHtml(line) : line);
                    }
                }
                builder.setStyle(inbox);
            } else if (bigText != null && !bigText.isEmpty()) {
                Notification.BigTextStyle style = new Notification.BigTextStyle();
                style.bigText(richHtml ? fromHtml(bigText) : bigText);
                if (bigTitle != null && !bigTitle.isEmpty()) {
                    style.setBigContentTitle(bigTitle);
                }
                if (summaryText != null && !summaryText.isEmpty()) {
                    style.setSummaryText(summaryText);
                }
                builder.setStyle(style);
            }
        }

        if (actionLabels != null) {
            for (int i = 0; i < actionLabels.length && i < 3; i++) {
                addActionButton(builder, id, i, actionLabels[i]);
            }
        }

        sManager.notify(id, builder.build());
    }

    private static boolean applyCustomCardViews(
            Notification.Builder builder,
            String title, String bigTitle, String bigText,
            String subText, String summaryText,
            int accentArgb, String badgeText, boolean richHtml) {
        try {
            String pkg = sActivity.getPackageName();
            Resources res = sActivity.getResources();
            int compactId = res.getIdentifier("notif_card_compact", "layout", pkg);
            int bigId = res.getIdentifier("notif_card_big", "layout", pkg);
            if (compactId == 0 || bigId == 0) return false;
            int headsUpId = res.getIdentifier("notif_card_headsup", "layout", pkg);
            if (headsUpId == 0) headsUpId = compactId;

            int idAccent = res.getIdentifier("notif_accent", "id", pkg);
            int idBadge = res.getIdentifier("notif_badge", "id", pkg);
            int idSub = res.getIdentifier("notif_sub", "id", pkg);
            int idTitle = res.getIdentifier("notif_title", "id", pkg);
            int idBody = res.getIdentifier("notif_body", "id", pkg);
            int idFooter = res.getIdentifier("notif_footer", "id", pkg);

            int accent = accentArgb != 0 ? accentArgb : 0xFFEE5E48;
            CharSequence formattedBody = richHtml ? fromHtml(bigText) : bigText;
            String shownTitle = (bigTitle != null && !bigTitle.isEmpty()) ? bigTitle : title;
            String pillLabel = (badgeText != null && !badgeText.isEmpty()) ? badgeText : "SYNTHOS";

            RemoteViews compact = new RemoteViews(pkg, compactId);
            populateCard(compact, idAccent, idBadge, idSub, idTitle, idBody, idFooter,
                    accent, pillLabel, subText, shownTitle, formattedBody, null);

            RemoteViews headsUp = new RemoteViews(pkg, headsUpId);
            populateCard(headsUp, idAccent, idBadge, idSub, idTitle, idBody, idFooter,
                    accent, pillLabel, subText, shownTitle, formattedBody, summaryText);

            RemoteViews big = new RemoteViews(pkg, bigId);
            populateCard(big, idAccent, idBadge, idSub, idTitle, idBody, idFooter,
                    accent, pillLabel, subText, shownTitle, formattedBody, summaryText);

            builder.setStyle(new Notification.DecoratedCustomViewStyle());
            builder.setCustomContentView(compact);
            builder.setCustomHeadsUpContentView(headsUp);
            builder.setCustomBigContentView(big);
            return true;
        } catch (Throwable t) {
            return false;
        }
    }

    private static void populateCard(
            RemoteViews rv,
            int idAccent, int idBadge, int idSub, int idTitle, int idBody, int idFooter,
            int accentArgb, String pillLabel, String subText,
            String title, CharSequence body, String footer) {
        if (idAccent != 0) {
            rv.setInt(idAccent, "setColorFilter", accentArgb);
        }
        if (idBadge != 0) {
            rv.setTextViewText(idBadge, pillLabel);
            rv.setTextColor(idBadge, accentArgb);
        }
        if (idSub != 0) {
            if (subText != null && !subText.isEmpty()) {
                rv.setTextViewText(idSub, subText);
                rv.setViewVisibility(idSub, View.VISIBLE);
            } else {
                rv.setViewVisibility(idSub, View.GONE);
            }
        }
        if (idTitle != 0) {
            rv.setTextViewText(idTitle, title != null ? title : "");
        }
        if (idBody != 0) {
            rv.setTextViewText(idBody, body != null ? body : "");
        }
        if (idFooter != 0) {
            if (footer != null && !footer.isEmpty()) {
                rv.setTextViewText(idFooter, footer);
                rv.setViewVisibility(idFooter, View.VISIBLE);
            } else {
                rv.setViewVisibility(idFooter, View.GONE);
            }
        }
    }

    private static CharSequence fromHtml(String s) {
        if (Build.VERSION.SDK_INT >= 24) {
            return Html.fromHtml(s, Html.FROM_HTML_MODE_COMPACT);
        }
        return Html.fromHtml(s);
    }

    private static void addActionButton(Notification.Builder builder, int id, int i, String raw) {
        if (raw == null || raw.isEmpty()) return;
        String label = raw;
        boolean dismissOnly = false;
        boolean openApp = false;
        if (raw.startsWith("dismiss:")) {
            label = raw.substring("dismiss:".length());
            dismissOnly = true;
        } else if (raw.startsWith("open:")) {
            label = raw.substring("open:".length());
            openApp = true;
        }
        Intent intent = new Intent(ACTION_NOTIFICATION);
        intent.setPackage(sActivity.getPackageName());
        intent.putExtra("notif_id", id);
        intent.putExtra("action_idx", i);
        intent.putExtra("dismiss", dismissOnly);
        intent.putExtra("open_app", openApp);
        PendingIntent pi = PendingIntent.getBroadcast(
                sActivity,
                id * 10 + i,
                intent,
                PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE
        );
        builder.addAction(0, label, pi);
    }

    private static Bitmap renderBadgeBitmap(String text, int accentArgb) {
        try {
            int size = 128;
            Bitmap bmp = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888);
            Canvas c = new Canvas(bmp);
            int r = Color.red(accentArgb);
            int g = Color.green(accentArgb);
            int b = Color.blue(accentArgb);
            int topColor = Color.rgb(
                    Math.min(255, r + 30),
                    Math.min(255, g + 30),
                    Math.min(255, b + 30)
            );
            int botColor = Color.rgb(
                    Math.max(0, r - 24),
                    Math.max(0, g - 24),
                    Math.max(0, b - 24)
            );
            Paint bg = new Paint(Paint.ANTI_ALIAS_FLAG);
            bg.setShader(new LinearGradient(0, 0, 0, size, topColor, botColor, Shader.TileMode.CLAMP));
            RectF rect = new RectF(4, 4, size - 4, size - 4);
            c.drawRoundRect(rect, 34, 34, bg);

            Paint rim = new Paint(Paint.ANTI_ALIAS_FLAG);
            rim.setStyle(Paint.Style.STROKE);
            rim.setStrokeWidth(3f);
            rim.setColor(0x38FFFFFF);
            c.drawRoundRect(new RectF(5.5f, 5.5f, size - 5.5f, size - 5.5f), 32.5f, 32.5f, rim);

            Paint tp = new Paint(Paint.ANTI_ALIAS_FLAG);
            tp.setColor(Color.WHITE);
            tp.setTypeface(Typeface.create(Typeface.SANS_SERIF, Typeface.BOLD));
            tp.setTextAlign(Paint.Align.CENTER);
            tp.setTextSize(text.length() <= 1 ? 66f : 52f);
            Paint.FontMetrics fm = tp.getFontMetrics();
            float cy = size * 0.5f - (fm.ascent + fm.descent) * 0.5f;
            c.drawText(text, size * 0.5f, cy, tp);
            return bmp;
        } catch (Throwable t) {
            return null;
        }
    }

    // ── Progress notification ────────────────────────────────────────────

    public static void notifyProgress(int id, String channelId, String title, String text,
                                      int max, int progress, boolean indeterminate) {
        if (sActivity == null || sManager == null) return;

        int icon = sActivity.getApplicationInfo().icon;
        Notification.Builder builder = new Notification.Builder(sActivity, channelId)
                .setSmallIcon(icon)
                .setContentTitle(title)
                .setContentText(text)
                .setOngoing(true)
                .setProgress(max, progress, indeterminate);

        sManager.notify(id, builder.build());
    }

    // ── Chronometer notification ─────────────────────────────────────────

    public static void notifyChronometer(int id, String channelId, String title,
                                         long whenMs, boolean countDown) {
        if (sActivity == null || sManager == null) return;

        int icon = sActivity.getApplicationInfo().icon;
        Notification.Builder builder = new Notification.Builder(sActivity, channelId)
                .setSmallIcon(icon)
                .setContentTitle(title)
                .setUsesChronometer(true)
                .setChronometerCountDown(countDown)
                .setWhen(whenMs)
                .setOngoing(true);

        sManager.notify(id, builder.build());
    }

    // ── Cancel ───────────────────────────────────────────────────────────

    public static void cancel(int id) {
        if (sManager != null) sManager.cancel(id);
    }

    public static void cancelAll() {
        if (sManager != null) sManager.cancelAll();
    }

    // ── Permission ───────────────────────────────────────────────────────

    public static boolean hasPermission() {
        if (sActivity == null) return false;
        if (Build.VERSION.SDK_INT >= 33) {
            return sActivity.checkSelfPermission("android.permission.POST_NOTIFICATIONS")
                    == PackageManager.PERMISSION_GRANTED;
        }
        return true;
    }

    public static void requestPermission() {
        if (sActivity == null) return;
        if (Build.VERSION.SDK_INT >= 33) {
            sActivity.requestPermissions(
                    new String[]{"android.permission.POST_NOTIFICATIONS"}, 9001);
        }
    }

    // ── Scheduled Alarms ─────────────────────────────────────────────────

    /**
     * Schedule a notification to fire after delaySecs seconds, even if app is killed.
     * Uses AlarmManager.setExactAndAllowWhileIdle for reliable delivery.
     */
    public static void scheduleAlarm(int alarmId, int delaySecs,
                                     String channelId, String title, String text) {
        if (sActivity == null || sAlarmManager == null) return;

        Intent intent = new Intent(ACTION_ALARM);
        intent.setPackage(sActivity.getPackageName());
        intent.putExtra("alarm_id", alarmId);
        intent.putExtra("channel_id", channelId);
        intent.putExtra("title", title);
        intent.putExtra("text", text);

        PendingIntent pi = PendingIntent.getBroadcast(
                sActivity,
                alarmId + 5000, // offset to avoid collision with notification IDs
                intent,
                PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE
        );

        long triggerAt = SystemClock.elapsedRealtime() + (long) delaySecs * 1000L;
        sAlarmManager.setExactAndAllowWhileIdle(
                AlarmManager.ELAPSED_REALTIME_WAKEUP,
                triggerAt,
                pi
        );
    }

    /**
     * Cancel a previously scheduled alarm.
     */
    public static void cancelAlarm(int alarmId) {
        if (sActivity == null || sAlarmManager == null) return;

        Intent intent = new Intent(ACTION_ALARM);
        intent.setPackage(sActivity.getPackageName());

        PendingIntent pi = PendingIntent.getBroadcast(
                sActivity,
                alarmId + 5000,
                intent,
                PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE
        );

        sAlarmManager.cancel(pi);
    }

    // ── Launch intent helper ────────────────────────────────────────────

    private static PendingIntent getLaunchIntent(Context context) {
        Intent intent = context.getPackageManager()
                .getLaunchIntentForPackage(context.getPackageName());
        if (intent == null) return null;
        intent.addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_CLEAR_TOP);
        return PendingIntent.getActivity(context, 0, intent,
                PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
    }

    // ── Action event polling ─────────────────────────────────────────────

    public static String pollAction() {
        return actionEvents.poll();
    }

    // ── BroadcastReceiver for action buttons ─────────────────────────────

    static class ActionReceiver extends BroadcastReceiver {
        @Override
        public void onReceive(Context context, Intent intent) {
            int notifId = intent.getIntExtra("notif_id", -1);
            int actionIdx = intent.getIntExtra("action_idx", -1);
            boolean dismiss = intent.getBooleanExtra("dismiss", false);
            boolean openApp = intent.getBooleanExtra("open_app", false);
            if (notifId >= 0 && (dismiss || openApp)) {
                NotificationManager nm = (NotificationManager)
                        context.getSystemService(Context.NOTIFICATION_SERVICE);
                if (nm != null) nm.cancel(notifId);
            }
            if (openApp) {
                Intent launch = context.getPackageManager()
                        .getLaunchIntentForPackage(context.getPackageName());
                if (launch != null) {
                    launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK
                            | Intent.FLAG_ACTIVITY_SINGLE_TOP
                            | Intent.FLAG_ACTIVITY_CLEAR_TOP);
                    context.startActivity(launch);
                }
            }
            if (notifId >= 0 && actionIdx >= 0) {
                actionEvents.add("A:" + notifId + ":" + actionIdx);
            }
        }
    }

    // ── BroadcastReceiver for scheduled alarms ───────────────────────────

    static class AlarmReceiver extends BroadcastReceiver {
        @Override
        public void onReceive(Context context, Intent intent) {
            int alarmId = intent.getIntExtra("alarm_id", -1);
            String channelId = intent.getStringExtra("channel_id");
            String title = intent.getStringExtra("title");
            String text = intent.getStringExtra("text");

            if (alarmId < 0 || channelId == null || title == null) return;

            // Ensure channel exists
            NotificationManager nm = (NotificationManager)
                    context.getSystemService(Context.NOTIFICATION_SERVICE);
            if (nm == null) return;

            int icon = context.getApplicationInfo().icon;
            Notification.Builder nb = new Notification.Builder(context, channelId)
                    .setSmallIcon(icon)
                    .setContentTitle(title)
                    .setContentText(text != null ? text : "")
                    .setAutoCancel(true);

            // Add launch intent so tapping notification opens the app
            Intent launchIntent = context.getPackageManager()
                    .getLaunchIntentForPackage(context.getPackageName());
            if (launchIntent != null) {
                launchIntent.addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_CLEAR_TOP);
                PendingIntent pi = PendingIntent.getActivity(context, 0, launchIntent,
                        PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
                nb.setContentIntent(pi);
            }

            Notification notification = nb.build();

            nm.notify(alarmId, notification);

            // Also enqueue event for Rust polling
            actionEvents.add("ALARM:" + alarmId);
        }
    }
}
