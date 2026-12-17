package opentmf.app;

import android.app.NativeActivity;
import android.content.Intent;

/**
 * NativeActivity ignores onNewIntent, so a file opened while the app runs (launchMode singleTask) would be lost.
 * Keeping it as the current intent lets the native side read it with getIntent() (src/intent.rs).
 */
public class MainActivity extends NativeActivity {
    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
    }

    /**
     * Opens the system's package installer for the verified update (src/update.rs, served by ApkProvider); the
     * player confirms there. Called from the native thread.
     */
    public void installUpdate() {
        runOnUiThread(() -> {
            Intent i = new Intent(Intent.ACTION_VIEW);
            i.setDataAndType(ApkProvider.URI, ApkProvider.APK_TYPE);
            i.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_ACTIVITY_NEW_TASK);
            try {
                startActivity(i);
            } catch (RuntimeException e) {
                android.util.Log.w("tmf", "installer: " + e);
            }
        });
    }

    /** FLAG_KEEP_SCREEN_ON while a race or replay runs (src/screen.rs). Called from the native thread. */
    public void keepScreenOn(boolean on) {
        runOnUiThread(() -> {
            if (on) {
                getWindow().addFlags(android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
            } else {
                getWindow().clearFlags(android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
            }
        });
    }
}
