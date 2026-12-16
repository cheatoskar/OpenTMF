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
}
