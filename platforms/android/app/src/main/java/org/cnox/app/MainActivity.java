package org.cnox.app;

import android.Manifest;
import android.app.*;
import android.content.*;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.net.Uri;
import android.os.*;
import android.provider.MediaStore;
import android.provider.Settings;
import android.view.View;
import android.widget.*;
import com.google.zxing.*;
import com.google.zxing.common.HybridBinarizer;
import java.io.InputStream;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.*;

public final class MainActivity extends Activity {
    private static final int NOTIFICATIONS = 10, QR_IMAGE = 11, QR_CAMERA = 12;
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private LinearLayout page;
    private TextView status;
    private EditText invitation;

    @Override public void onCreate(Bundle state) {
        Appearance.apply(this);
        super.onCreate(state);
        render();
        acceptLink(getIntent());
    }

    @Override public void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        acceptLink(intent);
    }

    private boolean hasNotifications() {
        return (Build.VERSION.SDK_INT < 33 || checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED)
            && getSystemService(NotificationManager.class).areNotificationsEnabled();
    }

    private void render() {
        ScrollView scroll = new ScrollView(this);
        page = new LinearLayout(this);
        page.setOrientation(LinearLayout.VERTICAL);
        int padding = (int) (24 * getResources().getDisplayMetrics().density);
        page.setPadding(padding, padding * 2, padding, padding);
        scroll.addView(page);
        setContentView(scroll);
        text("CNox", 30);
        status = text("", 15);
        if (!hasNotifications()) {
            text("Welcome. Allow notifications so CNox can show alerts from the pools you join.", 18);
            button("Allow notifications", () -> {
                if (Build.VERSION.SDK_INT >= 33) requestPermissions(new String[]{ Manifest.permission.POST_NOTIFICATIONS }, NOTIFICATIONS);
            });
            button("Notification settings", () -> startActivity(new Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                .putExtra(Settings.EXTRA_APP_PACKAGE, getPackageName())));
            text("Android may restrict the connection while the screen is off. You can review battery restrictions in system settings.", 16);
            button("Battery optimization settings", this::batterySettings);
            return;
        }
        EditText origin = input("Server HTTPS address");
        EditText name = input("Device name");
        button("Register device", () -> call("register", payload("server", origin.getText().toString(),
            "name", name.getText().toString()), result -> status.setText("Device ID " + result.optString("device_id"))));
        invitation = input("Invitation ID or link");
        button("Review invitation", () -> review(invitation.getText().toString()));
        button("Import QR image", () -> startActivityForResult(new Intent(Intent.ACTION_OPEN_DOCUMENT)
            .addCategory(Intent.CATEGORY_OPENABLE).setType("image/*"), QR_IMAGE));
        button("Scan QR with camera", () -> {
            try { startActivityForResult(new Intent(MediaStore.ACTION_IMAGE_CAPTURE), QR_CAMERA); }
            catch (ActivityNotFoundException error) { status.setText("No camera app is available. Import a QR image."); }
        });
        button("Start background delivery", () -> {
            startForegroundService(new Intent(this, ReceiverService.class));
            status.setText("See the CNox connection notification for status.");
        });
        button("Stop background delivery", () -> {
            stopService(new Intent(this, ReceiverService.class));
            status.setText("Background delivery stopped.");
        });
        button("Battery optimization settings", this::batterySettings);
        button(Appearance.isDark(this) ? "Use light theme" : "Use dark theme", () -> {
            Appearance.toggle(this);
            recreate();
        });
        button("Device and pools", () -> call("profile", new JSONObject(), result -> display("Device and pools", result.toString())));
        button("Recent notifications", () -> call("history", new JSONObject(), result -> display("Recent notifications", result.toString())));
    }

    private void display(String title, String body) {
        TextView text = new TextView(this);
        text.setPadding(24, 24, 24, 24);
        text.setTextIsSelectable(true);
        text.setText(body);
        ScrollView scroll = new ScrollView(this);
        scroll.addView(text);
        new AlertDialog.Builder(this).setTitle(title).setView(scroll).setPositiveButton("Done", null).show();
    }

    private void acceptLink(Intent intent) {
        if (Intent.ACTION_VIEW.equals(intent.getAction()) && intent.getData() != null && invitation != null) {
            invitation.setText(intent.getDataString());
            review(intent.getDataString());
        }
    }

    private void review(String invite) {
        JSONObject request = payload("invite", invite.trim());
        call("preview", request, result -> {
            JSONObject item = result.optJSONObject("pool");
            if (item == null) item = result.optJSONObject("service");
            if (item == null) { status.setText("The invitation details are unavailable."); return; }
            Object permissions = result.opt("permissions");
            if (permissions == null) permissions = item.opt("permissions");
            String summary = "Server " + result.optString("server") + "\nProvider " + item.optString("provider")
                + "\nPermissions " + permissions;
            new AlertDialog.Builder(this).setTitle(item.optString("name")).setMessage(summary)
                .setNegativeButton("Cancel", null)
                .setPositiveButton("Accept", (dialog, which) -> call("join", request, ignored -> status.setText("Invitation accepted."))).show();
        });
    }

    private void batterySettings() {
        try { startActivity(new Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS)); }
        catch (ActivityNotFoundException error) {
            startActivity(new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:" + getPackageName())));
        }
    }

    @Override public void onRequestPermissionsResult(int code, String[] permissions, int[] grants) {
        super.onRequestPermissionsResult(code, permissions, grants);
        if (code == NOTIFICATIONS) render();
    }

    @Override public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (focused && (invitation != null) != hasNotifications()) {
            invitation = null;
            render();
        }
    }

    @Override protected void onActivityResult(int code, int result, Intent data) {
        super.onActivityResult(code, result, data);
        if (result != RESULT_OK || data == null || (code != QR_IMAGE && code != QR_CAMERA)) return;
        worker.execute(() -> {
            try {
                Bitmap image = code == QR_IMAGE ? readImage(data.getData()) : (Bitmap) data.getExtras().get("data");
                int width = image.getWidth(), height = image.getHeight();
                int[] pixels = new int[width * height];
                image.getPixels(pixels, 0, width, 0, 0, width, height);
                String link = new MultiFormatReader().decode(new BinaryBitmap(
                    new HybridBinarizer(new RGBLuminanceSource(width, height, pixels)))).getText();
                runOnUiThread(() -> {
                    if (invitation != null) { invitation.setText(link); review(link); }
                });
            } catch (Exception error) {
                runOnUiThread(() -> status.setText("No readable invitation QR was found."));
            }
        });
    }

    private Bitmap readImage(Uri uri) throws Exception {
        BitmapFactory.Options options = new BitmapFactory.Options();
        options.inJustDecodeBounds = true;
        try (InputStream stream = getContentResolver().openInputStream(uri)) { BitmapFactory.decodeStream(stream, null, options); }
        if (options.outWidth <= 0 || options.outHeight <= 0) throw new IllegalArgumentException("Invalid image");
        options.inSampleSize = 1;
        while (Math.max(options.outWidth, options.outHeight) / options.inSampleSize > 2048) options.inSampleSize *= 2;
        options.inJustDecodeBounds = false;
        try (InputStream stream = getContentResolver().openInputStream(uri)) { return BitmapFactory.decodeStream(stream, null, options); }
    }

    private interface ResultHandler { void accept(JSONObject result); }

    private void call(String operation, JSONObject request, ResultHandler success) {
        worker.execute(() -> {
            try {
                JSONObject response = new JSONObject(NativeBridge.configure(getNoBackupFilesDir().getAbsolutePath(), operation, request.toString()));
                runOnUiThread(() -> {
                    if (isDestroyed()) return;
                    if (response.optBoolean("ok")) {
                        Object result = response.opt("result");
                        success.accept(result instanceof JSONObject ? (JSONObject) result : payload("history", result.toString()));
                    } else status.setText(response.optString("error"));
                });
            } catch (Exception error) {
                runOnUiThread(() -> status.setText("Unable to complete the CNox operation."));
            }
        });
    }

    private JSONObject payload(String... fields) {
        JSONObject data = new JSONObject();
        try { for (int i = 0; i < fields.length; i += 2) data.put(fields[i], fields[i + 1]); }
        catch (JSONException error) { throw new IllegalArgumentException(error); }
        return data;
    }

    private TextView text(String value, int size) {
        TextView text = new TextView(this);
        text.setText(value);
        text.setTextSize(size);
        page.addView(text);
        return text;
    }

    private EditText input(String hint) {
        EditText field = new EditText(this);
        field.setHint(hint);
        field.setSingleLine();
        page.addView(field);
        return field;
    }

    private void button(String label, Runnable action) {
        Button button = new Button(this);
        button.setText(label);
        button.setOnClickListener((View ignored) -> action.run());
        page.addView(button);
    }

    @Override protected void onDestroy() {
        worker.shutdownNow();
        super.onDestroy();
    }
}
