package opentmf.app;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;

import java.io.File;
import java.io.FileNotFoundException;

/**
 * Serves exactly one file, the verified update update/opentmf.apk in the app's private storage, read-only to the
 * package installer (FileProvider without AndroidX). Not exported: only the installer gets access, through the
 * read grant of MainActivity.installUpdate.
 */
public class ApkProvider extends ContentProvider {
    public static final String AUTHORITY = "opentmf.app.update";
    public static final Uri URI = Uri.parse("content://" + AUTHORITY + "/opentmf.apk");
    public static final String APK_TYPE = "application/vnd.android.package-archive";

    private File apk() {
        return new File(new File(getContext().getFilesDir(), "update"), "opentmf.apk");
    }

    private boolean ours(Uri uri) {
        return URI.equals(uri);
    }

    @Override
    public boolean onCreate() {
        return true;
    }

    @Override
    public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        if (!ours(uri) || !"r".equals(mode)) {
            throw new FileNotFoundException(uri.toString());
        }
        return ParcelFileDescriptor.open(apk(), ParcelFileDescriptor.MODE_READ_ONLY);
    }

    @Override
    public String getType(Uri uri) {
        return ours(uri) ? APK_TYPE : null;
    }

    @Override
    public Cursor query(Uri uri, String[] projection, String selection, String[] args, String sort) {
        if (!ours(uri)) {
            return null;
        }
        File f = apk();
        String[] cols = projection != null ? projection : new String[] {OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE};
        MatrixCursor c = new MatrixCursor(cols, 1);
        Object[] row = new Object[cols.length];
        for (int i = 0; i < cols.length; i++) {
            if (OpenableColumns.DISPLAY_NAME.equals(cols[i])) {
                row[i] = f.getName();
            } else if (OpenableColumns.SIZE.equals(cols[i])) {
                row[i] = f.length();
            }
        }
        c.addRow(row);
        return c;
    }

    @Override
    public Uri insert(Uri uri, ContentValues values) {
        return null;
    }

    @Override
    public int update(Uri uri, ContentValues values, String selection, String[] args) {
        return 0;
    }

    @Override
    public int delete(Uri uri, String selection, String[] args) {
        return 0;
    }
}
