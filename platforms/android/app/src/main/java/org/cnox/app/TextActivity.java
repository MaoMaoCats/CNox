package org.cnox.app;

import android.app.Activity;
import android.os.Bundle;
import android.widget.ScrollView;
import android.widget.TextView;

public final class TextActivity extends Activity {
    @Override public void onCreate(Bundle state) {
        Appearance.apply(this);
        super.onCreate(state);
        TextView text = new TextView(this);
        text.setPadding(24, 24, 24, 24);
        text.setTextIsSelectable(true);
        text.setText(getIntent().getStringExtra("text"));
        ScrollView scroll = new ScrollView(this);
        scroll.addView(text);
        setContentView(scroll);
    }
}
