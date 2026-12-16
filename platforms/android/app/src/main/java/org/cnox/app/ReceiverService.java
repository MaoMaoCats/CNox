package org.cnox.app;

import android.app.*;
import android.content.*;
import android.net.Uri;
import android.os.*;
import org.json.*;

public final class ReceiverService extends Service {
    private static final String BACKGROUND = "connection";
    private static final String NOTICES = "notifications";
    private static final int CONNECTION_ID = 1;
    private NotificationManager notifications;
    private Thread worker;

    @Override public void onCreate() {
        super.onCreate();
        notifications = getSystemService(NotificationManager.class);
        notifications.createNotificationChannel(new NotificationChannel(BACKGROUND, "Background connection", NotificationManager.IMPORTANCE_LOW));
        notifications.createNotificationChannel(new NotificationChannel(NOTICES, "CNox notifications", NotificationManager.IMPORTANCE_DEFAULT));
    }

    @Override public int onStartCommand(Intent request, int flags, int startId) {
        if (request != null && "stop".equals(request.getAction())) {
            stopSelf();
            return START_NOT_STICKY;
        }
        if (request != null && "action".equals(request.getAction())) {
            if (worker != null) NativeBridge.action(request.getStringExtra("notification"), request.getStringExtra("button"));
            else stopSelf();
            return START_NOT_STICKY;
        }
        if (worker == null) {
            startForeground(CONNECTION_ID, connection("Connecting"));
            worker = new Thread(() -> {
                NativeBridge.listen(getNoBackupFilesDir().getAbsolutePath(), this);
                stopSelf();
            }, "CNox receiver");
            worker.start();
        }
        return START_NOT_STICKY;
    }

    private Notification connection(String status) {
        PendingIntent home = PendingIntent.getActivity(this, 0, new Intent(this, MainActivity.class),
            PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        PendingIntent stop = PendingIntent.getService(this, 0, new Intent(this, ReceiverService.class).setAction("stop"),
            PendingIntent.FLAG_IMMUTABLE);
        return new Notification.Builder(this, BACKGROUND).setSmallIcon(android.R.drawable.ic_dialog_info)
            .setContentTitle("CNox").setContentText(status).setOngoing(true).setOnlyAlertOnce(true).setContentIntent(home)
            .addAction(new Notification.Action.Builder(null, "Stop", stop).build()).build();
    }

    public void updateStatus(String status) {
        notifications.notify(CONNECTION_ID, connection(status));
    }

    private PendingIntent action(String notification, String button) {
        Intent intent = new Intent(this, ReceiverService.class).setAction("action")
            .setData(new Uri.Builder().scheme("cnox-action").authority("notice").appendPath(notification).appendPath(button).build())
            .putExtra("notification", notification).putExtra("button", button);
        return PendingIntent.getService(this, 0, intent, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
    }

    public void showNotice(String serialized) throws JSONException {
        JSONObject notice = new JSONObject(serialized);
        JSONObject content = notice.getJSONObject("content");
        String id = notice.getString("notification_id");
        String description = content.getString("description");
        Notification.Builder notification = new Notification.Builder(this, NOTICES)
            .setSmallIcon(android.R.drawable.ic_dialog_info).setContentTitle(content.getString("title"))
            .setContentText(description).setStyle(new Notification.BigTextStyle().bigText(description))
            .setContentIntent(action(id, "")).setOnlyAlertOnce(true).setAutoCancel(true);
        JSONArray buttons = content.getJSONArray("buttons");
        for (int i = 0; i < buttons.length(); i++) {
            JSONObject button = buttons.getJSONObject(i);
            String type = button.getString("type");
            PendingIntent activation;
            if ("link".equals(type)) {
                Uri url = Uri.parse(button.getString("url"));
                if (!"https".equals(url.getScheme()) && !"http".equals(url.getScheme())) continue;
                activation = PendingIntent.getActivity(this, 0, new Intent(Intent.ACTION_VIEW, url), PendingIntent.FLAG_IMMUTABLE);
            } else if ("view_text".equals(type)) {
                Intent intent = new Intent(this, TextActivity.class)
                    .setData(Uri.parse("cnox-text://notice/" + id + "/" + i))
                    .putExtra("text", button.getString("content"));
                activation = PendingIntent.getActivity(this, 0, intent, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
            } else {
                activation = action(id, button.getString("id"));
            }
            notification.addAction(new Notification.Action.Builder(null, button.getString("text"), activation).build());
        }
        notifications.notify(id, 0, notification.build());
    }

    public void removeNotice(String id) { notifications.cancel(id, 0); }

    public void openUrl(String url) {
        startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
    }

    public void viewText(String text) {
        startActivity(new Intent(this, TextActivity.class).putExtra("text", text).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
    }

    @Override public void onDestroy() {
        NativeBridge.stop();
        stopForeground(STOP_FOREGROUND_REMOVE);
        super.onDestroy();
    }

    @Override public IBinder onBind(Intent intent) { return null; }
}
