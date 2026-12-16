package org.cnox.app;

import android.app.Activity;
import android.content.Context;
import android.content.SharedPreferences;
import android.content.res.Configuration;

final class Appearance {
    private static SharedPreferences preferences(Context context) {
        return context.getSharedPreferences("appearance", Context.MODE_PRIVATE);
    }

    static boolean isDark(Context context) {
        int mode = context.getResources().getConfiguration().uiMode & Configuration.UI_MODE_NIGHT_MASK;
        return preferences(context).getBoolean("dark", mode == Configuration.UI_MODE_NIGHT_YES);
    }

    static void apply(Activity activity) {
        activity.setTheme(isDark(activity) ? android.R.style.Theme_Material_NoActionBar
            : android.R.style.Theme_Material_Light_NoActionBar);
    }

    static void toggle(Context context) {
        preferences(context).edit().putBoolean("dark", !isDark(context)).apply();
    }

    private Appearance() {}
}
