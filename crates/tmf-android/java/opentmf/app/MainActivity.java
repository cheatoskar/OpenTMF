package opentmf.app;

import android.app.NativeActivity;
import android.content.Intent;
import android.view.View;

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
     * Three-button navigation: the fullscreen theme hides only the status bar, and the button bar lies over the right
     * edge and takes the touches there. Swiping from the edge still shows it for a moment.
     */
    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (!hasFocus) {
            return;
        }
        if (android.os.Build.VERSION.SDK_INT >= 30) {
            android.view.WindowInsetsController c = getWindow().getInsetsController();
            if (c != null) {
                c.setSystemBarsBehavior(android.view.WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
                c.hide(android.view.WindowInsets.Type.systemBars());
            }
        } else {
            getWindow().getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                    | View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                    | View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                    | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
        }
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
