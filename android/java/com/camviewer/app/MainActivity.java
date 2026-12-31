package com.camviewer.app;

import android.Manifest;
import android.app.Activity;
import android.app.PictureInPictureParams;
import android.content.ContentValues;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.res.Configuration;
import android.graphics.Rect;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Environment;
import android.provider.MediaStore;
import android.util.Rational;
import android.view.View;
import android.view.WindowManager;
import android.webkit.*;
import android.widget.FrameLayout;
import android.widget.Toast;
import java.io.*;
import java.net.HttpURLConnection;
import java.net.URL;

public class MainActivity extends Activity {
    static final String OPEN = "com.camviewer.app.OPEN_";      // the widget's shortcuts
    private static final int MICROPHONE = 1;
    private String wanted, code;
    private boolean loaded, shown, pipAvailable, systemAutoPip;
    private Rect pipSource, appliedSource;
    private FrameLayout root;
    private WebView web;
    private View full;
    private WebChromeClient.CustomViewCallback fullDone;
    private PermissionRequest asking;
    // App lock: the page and the camera stay off until the phone itself has checked who is there.
    private static final int UNLOCK = 2;
    private static final int DRIVE_EXPORT = 3;
    private static final int DRIVE_LOGIN = 4;
    private String loginNonce;
    private String clipBase, driveSource;
    private boolean locked, checking, started, ask;
    private View cover;
    private Runnable passed;
    private java.util.function.Consumer<String> refused;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        root = new FrameLayout(this);
        web = new WebView(this);
        root.addView(web);
        setContentView(root);
        web.setBackgroundColor(0xff0d100f);
        cover = cover();
        root.addView(cover, new FrameLayout.LayoutParams(-1, -1));
        lock(locks());
        WebSettings s = web.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        s.setMediaPlaybackRequiresUserGesture(false);
        s.setAllowFileAccess(false);
        s.setAllowContentAccess(false);
        Engine.ready(this);
        String address = Engine.start(Engine.folder(this).getPath());
        if (address == null) {
            Toast.makeText(this, "CamViewer could not start. Restart your phone and try again.", Toast.LENGTH_LONG).show();
            finish();
            return;
        }
        final String home = address.substring(0, address.indexOf("/?") + 1);
        clipBase=home+"api/download?name=";
        web.setWebViewClient(new WebViewClient() {
            @Override public boolean shouldOverrideUrlLoading(WebView v, WebResourceRequest r) { return !r.getUrl().toString().startsWith(home); }
            @Override public void onPageFinished(WebView v, String url) { loaded = true; go(); updateAutoPip(); }
            @Override public boolean onRenderProcessGone(WebView v, RenderProcessGoneDetail d) { recreate(); return true; }
        });
        web.setWebChromeClient(new WebChromeClient() {
            @Override public void onPermissionRequest(PermissionRequest r) {
                String[] wanted = r.getResources();
                if (!r.getOrigin().toString().startsWith(home.substring(0, home.length() - 1)) || wanted.length != 1
                        || !PermissionRequest.RESOURCE_AUDIO_CAPTURE.equals(wanted[0])) { r.deny(); return; }
                if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) { r.grant(wanted); return; }
                asking = r;
                requestPermissions(new String[]{Manifest.permission.RECORD_AUDIO}, MICROPHONE);
            }
            @Override public void onShowCustomView(View v, CustomViewCallback done) {
                if (full != null) { done.onCustomViewHidden(); return; }
                full = v;
                fullDone = done;
                root.addView(v, new FrameLayout.LayoutParams(-1, -1));
                web.setVisibility(View.INVISIBLE);
                root.setSystemUiVisibility(View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY);
                updateAutoPip();
            }
            @Override public void onHideCustomView() { leaveFull(); }
        });
        web.setDownloadListener((url, agent, disposition, type, size) -> {
            if (url.startsWith(home)) new Thread(() -> save(url, URLUtil.guessFileName(url, disposition, type), type)).start();
        });
        web.addJavascriptInterface(new Phone(), "phone");
        web.loadUrl(address);
        if (state == null && (getIntent().getFlags() & Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) == 0) want(getIntent());
    }
    private boolean locks() { return getPreferences(MODE_PRIVATE).getBoolean("lock", false); }
    private View cover() {
        android.widget.LinearLayout box = new android.widget.LinearLayout(this);
        box.setOrientation(android.widget.LinearLayout.VERTICAL);
        box.setGravity(android.view.Gravity.CENTER);
        box.setBackgroundColor(0xff0d100f);
        box.setClickable(true);
        android.widget.TextView text = new android.widget.TextView(this);
        text.setText("CamViewer is locked");
        text.setTextColor(0xffeef1ef);
        text.setTextSize(20);
        android.widget.Button open = new android.widget.Button(this);
        open.setText("Unlock");
        open.setOnClickListener(v -> unlock());
        box.addView(text, new android.widget.LinearLayout.LayoutParams(-2, -2));
        android.widget.LinearLayout.LayoutParams p = new android.widget.LinearLayout.LayoutParams(-2, -2);
        p.topMargin = (int) (24 * getResources().getDisplayMetrics().density);
        box.addView(open, p);
        return box;
    }
    private void secure() {
        // Keeps the picture out of the list of recent apps too.
        if (locks()) getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE); else getWindow().clearFlags(WindowManager.LayoutParams.FLAG_SECURE);
    }
    private void lock(boolean on) {
        locked = on;
        secure();
        if (on) leaveFull();
        web.setVisibility(on ? View.INVISIBLE : View.VISIBLE);
        cover.setVisibility(on ? View.VISIBLE : View.GONE);
        if (on) cover.bringToFront();
        MonitorService.privateView=locks();
        MonitorService.visible=started && !on;
        Engine.active(MonitorService.visible || MonitorService.running());
        if (!on) go();
        updateAutoPip();
    }
    private void unlock() {
        // The user has removed the phone's screen lock since: there is nothing left to check against.
        if (!getSystemService(android.app.KeyguardManager.class).isDeviceSecure()) { lock(false); return; }
        check("Unlock CamViewer", () -> lock(false), why -> { });
    }
    /** Let the phone check the fingerprint, face or screen lock. CamViewer never sees any of them. */
    private void check(String title, Runnable yes, java.util.function.Consumer<String> no) {
        if (checking) return;
        checking = true;
        updateAutoPip();
        passed = yes;
        refused = no;
        if (Build.VERSION.SDK_INT >= 30) {
            int kinds = android.hardware.biometrics.BiometricManager.Authenticators.BIOMETRIC_WEAK
                | android.hardware.biometrics.BiometricManager.Authenticators.DEVICE_CREDENTIAL;
            new android.hardware.biometrics.BiometricPrompt.Builder(this).setTitle(title).setAllowedAuthenticators(kinds).build()
                .authenticate(new android.os.CancellationSignal(), getMainExecutor(), new android.hardware.biometrics.BiometricPrompt.AuthenticationCallback() {
                    @Override public void onAuthenticationSucceeded(android.hardware.biometrics.BiometricPrompt.AuthenticationResult r) { checked(true, ""); }
                    @Override public void onAuthenticationError(int code, CharSequence why) { checked(false, why.toString()); }
                });
            return;
        }
        Intent ask = getSystemService(android.app.KeyguardManager.class).createConfirmDeviceCredentialIntent(title, null);
        if (ask == null) checked(false, "Set a screen lock in your phone's settings first."); else startActivityForResult(ask, UNLOCK);
    }
    private void checked(boolean ok, String why) {
        if (!checking) return;
        checking = false;
        Runnable yes = passed;
        java.util.function.Consumer<String> no = refused;
        passed = null;
        refused = null;
        if (ok) yes.run(); else no.accept(why.isEmpty() ? "Not unlocked." : why);
        // The user left while being asked.
        if (!ok && !started && locks()) lock(true);
        updateAutoPip();
    }
    @Override protected void onActivityResult(int code, int result, Intent data) {
        super.onActivityResult(code, result, data);
        if (code == UNLOCK) checked(result == RESULT_OK, "");
        if (code == DRIVE_LOGIN) {
            try {
                finishDrive(result==RESULT_OK && data!=null
                    ? com.google.android.gms.auth.api.identity.Identity.getAuthorizationClient(this)
                        .getAuthorizationResultFromIntent(data).getAccessToken() : null);
            } catch(Exception cancelled){finishDrive(null);}
        }
        if (code == DRIVE_EXPORT) {
            final String source=driveSource;
            final Uri target=data==null?null:data.getData();
            if (result!=RESULT_OK || target==null || source==null || !"content".equals(target.getScheme())) {
                driveDone("cancelled");
            } else new Thread(()->copyToDocument(source,target),"CamViewer export").start();
        }
    }
    private void want(Intent i) {
        String a = i.getAction();
        if (a != null && a.startsWith(OPEN)) wanted = a.substring(OPEN.length());
        Uri u = i.getData();
        // A scanned pairing code. The page shows it and waits for the user to agree.
        if (Intent.ACTION_VIEW.equals(a) && u != null && "camviewer".equals(u.getScheme()) && u.getLastPathSegment() != null
                && u.getLastPathSegment().matches("[A-Z2-7]{60,80}")) code = u.getLastPathSegment();
    }
    @Override protected void onNewIntent(Intent i) { super.onNewIntent(i); want(i); }
    @Override protected void onResume() { super.onResume(); shown = true; if (ask) { ask = false; unlock(); } go(); updateAutoPip(); }
    @Override protected void onPause() { shown = false; super.onPause(); }
    private boolean mayFloat() {
        return loaded && started && pipAvailable && !locked && !checking && !isFinishing() && !isDestroyed()
            && getPreferences(MODE_PRIVATE).getBoolean("auto_pip", false);
    }
    private Rect sourceArea() {
        return full == null ? pipSource : new Rect(0, 0, root.getWidth(), root.getHeight());
    }
    private PictureInPictureParams pipParams(boolean auto) {
        PictureInPictureParams.Builder params = new PictureInPictureParams.Builder()
            .setAspectRatio(new Rational(16, 9));
        Rect area = sourceArea();
        if (area != null && !area.isEmpty()) params.setSourceRectHint(area);
        if (Build.VERSION.SDK_INT >= 31) params.setAutoEnterEnabled(auto).setSeamlessResizeEnabled(true);
        return params.build();
    }
    // Android 12+ can start PiP as part of the app switch gesture itself.
    private void updateAutoPip() {
        if (Build.VERSION.SDK_INT < 31 || !loaded || isDestroyed()) return;
        boolean on = mayFloat();
        if (systemAutoPip == on && (!on || java.util.Objects.equals(appliedSource,sourceArea()))) return;
        if (!new Phone().canPip()) return;
        try {
            setPictureInPictureParams(pipParams(on));
            systemAutoPip = on;
            appliedSource = sourceArea();
        } catch (IllegalStateException | IllegalArgumentException ignored) {
            systemAutoPip = false;
        }
    }
    @Override protected void onUserLeaveHint() {
        super.onUserLeaveHint();
        if (systemAutoPip || !shown || !mayFloat() || isInPictureInPictureMode()) return;
        Phone phone = new Phone();
        if (phone.canPip() && phone.autoPip()) {
            leaveFull();
            phone.pip();
        }
    }
    /** Follow the widget's shortcut once the page is there and on screen. */
    private void go() {
        if (locked) return;
        if (loaded && shown && code != null) {
            web.evaluateJavascript("window.pairWith?.('" + code + "')", null);
            code = null;
        }
        if (!loaded || !shown || wanted == null) return;
        String page = wanted;
        wanted = null;
        if (page.equals("small")) {
            // Android refuses this until the app has fully come to the front.
            web.postDelayed(() -> { Phone p = new Phone(); if (shown && !locked && p.canPip()) { showPip(true); p.pip(); } }, 400);
            return;
        }
        if (!page.equals("live") && !page.equals("playback") && !page.equals("events")) return;
        web.evaluateJavascript("document.querySelectorAll('dialog[open]').forEach(d=>d.close());location.hash='#" + page + "'", null);
    }
    /** What the page may ask of the phone. Only this app's own page is ever loaded. */
    private void background(boolean on) {
        if (on && Build.VERSION.SDK_INT>=33 && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)!=PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[]{Manifest.permission.POST_NOTIFICATIONS},3);
            return;
        }
        Intent i=new Intent(this,MonitorService.class);
        try {
            if(on) startForegroundService(i); else stopService(i);
            web.evaluateJavascript("window.monitorReply?.("+on+")",null);
        } catch(RuntimeException e) { web.evaluateJavascript("window.monitorReply?.(false)",null); }
    }
    private void finishDrive(String access){
        String nonce=loginNonce;loginNonce=null;
        if(nonce!=null)new Thread(()->Engine.driveLogin(nonce,access==null?"":access),"Drive sign-in").start();
    }
    private final class Phone {
        @JavascriptInterface public String driveRegistration(){
            try {
                android.content.pm.Signature certificate=getPackageManager()
                    .getPackageInfo(getPackageName(),PackageManager.GET_SIGNATURES).signatures[0];
                byte[] digest=java.security.MessageDigest.getInstance("SHA-1").digest(certificate.toByteArray());
                StringBuilder text=new StringBuilder();
                for(byte b:digest){if(text.length()>0)text.append(":");text.append(String.format("%02X",b&255));}
                return getPackageName()+" · SHA-1 "+text;
            } catch(Exception e){return getPackageName();}
        }
        @JavascriptInterface public void connectDrive(String nonce){
            runOnUiThread(()->{
                if(locked || !shown || nonce==null || !nonce.matches("[a-f0-9]{64}"))return;
                loginNonce=nonce;
                try {
                    com.google.android.gms.auth.api.identity.Identity.getAuthorizationClient(MainActivity.this)
                        .authorize(Engine.driveRequest(null)).addOnSuccessListener(result->{
                            if(!nonce.equals(loginNonce))return;
                            if(!result.hasResolution()){finishDrive(result.getAccessToken());return;}
                            try { startIntentSenderForResult(result.getPendingIntent().getIntentSender(),
                                DRIVE_LOGIN,null,0,0,0); }
                            catch(Exception e){finishDrive(null);}
                        }).addOnFailureListener(e->{if(nonce.equals(loginNonce))finishDrive(null);});
                } catch(RuntimeException e){finishDrive(null);}
            });
        }
        @JavascriptInterface public void saveDrive(String name,boolean pc) {
            runOnUiThread(()->{
                if(driveSource!=null)return;
                if(locked || !shown || name==null || !name.matches("[a-zA-Z0-9_-]{1,200}\\.mp4")) {
                    driveDone("error");return;
                }
                driveSource=clipBase+Uri.encode(name)+(pc?"&pc=1":"");
                Intent create=new Intent(Intent.ACTION_CREATE_DOCUMENT)
                    .addCategory(Intent.CATEGORY_OPENABLE).setType("video/mp4")
                    .putExtra(Intent.EXTRA_TITLE,name);
                try {startActivityForResult(create,DRIVE_EXPORT);}
                catch(RuntimeException e){driveDone("error");}
            });
        }
        @JavascriptInterface public boolean monitoring() {return MonitorService.running();}
        @JavascriptInterface public void monitor(boolean on) {runOnUiThread(()->background(on));}
        @JavascriptInterface public boolean canPip() { return getPackageManager().hasSystemFeature(PackageManager.FEATURE_PICTURE_IN_PICTURE); }
        @JavascriptInterface public boolean autoPip() { return getPreferences(MODE_PRIVATE).getBoolean("auto_pip", false); }
        @JavascriptInterface public void setAutoPip(boolean on) {
            getPreferences(MODE_PRIVATE).edit().putBoolean("auto_pip", on).apply();
            runOnUiThread(MainActivity.this::updateAutoPip);
        }
        @JavascriptInterface public void pipAvailable(boolean ready) {
            runOnUiThread(() -> { pipAvailable = ready; updateAutoPip(); });
        }
        @JavascriptInterface public void pipSource(float left, float top, float right, float bottom) {
            runOnUiThread(() -> {
                if (isDestroyed() || isInPictureInPictureMode() || full != null) return;
                int[] pos = new int[2];
                web.getLocationInWindow(pos);
                int w = web.getWidth(), h = web.getHeight();
                Rect area = new Rect(Math.round(left*w), Math.round(top*h), Math.round(right*w), Math.round(bottom*h));
                if (w<=0 || h<=0) return;
                if (!area.intersect(0, 0, w, h) || area.width()<2 || area.height()<2) area.set(0,0,w,h);
                area.offset(pos[0],pos[1]);
                pipSource = area;
                updateAutoPip();
            });
        }
        @JavascriptInterface public boolean canLock() { return true; }
        @JavascriptInterface public boolean locks() { return MainActivity.this.locks(); }
        /** The phone checks the user first, both ways: so nobody else can turn it off, and a lock that cannot be opened is never set. */
        @JavascriptInterface public void setLock(boolean on) {
            runOnUiThread(() -> {
                if (!getSystemService(android.app.KeyguardManager.class).isDeviceSecure()) {
                    if (on) { answer(false, "Set a screen lock in your phone's settings first."); return; }
                    keep(false);
                    return;
                }
                check(on ? "Turn on app lock" : "Turn off app lock", () -> keep(on), why -> answer(false, why));
            });
        }
        private void keep(boolean on) {
            getPreferences(MODE_PRIVATE).edit().putBoolean("lock", on).apply();
            secure();
            answer(true, "");
        }
        private void answer(boolean ok, String why) { web.evaluateJavascript("window.phoneLock?.(" + ok + "," + org.json.JSONObject.quote(why) + ")", null); }
        @JavascriptInterface public String model() { return Build.MODEL; }
        @JavascriptInterface public void pip() {
            runOnUiThread(() -> {
                boolean done = false;
                try { done = enterPictureInPictureMode(pipParams(mayFloat())); }
                catch (IllegalStateException | IllegalArgumentException e) { /* unavailable for this activity */ }
                if (done) return;
                showPip(false);
                Toast.makeText(MainActivity.this, "Allow picture-in-picture for CamViewer in your phone's settings.", Toast.LENGTH_LONG).show();
            });
        }
    }
    private void showPip(boolean on) { web.evaluateJavascript("window.phonePip?.(" + on + ")", null); }
    @Override public void onPictureInPictureModeChanged(boolean on, Configuration c) {
        super.onPictureInPictureModeChanged(on, c);
        if (on) leaveFull();
        showPip(on);
    }
    private void leaveFull() {
        if (full == null) return;
        root.removeView(full);
        full = null;
        web.setVisibility(View.VISIBLE);
        root.setSystemUiVisibility(0);
        fullDone.onCustomViewHidden();
        if (!isInPictureInPictureMode()) updateAutoPip();
    }
    @Override public void onRequestPermissionsResult(int code, String[] names, int[] results) {
        if (code==3) { background(results.length>0 && results[0]==PackageManager.PERMISSION_GRANTED); return; }
        if (code != MICROPHONE || asking == null) return;
        if (results.length > 0 && results[0] == PackageManager.PERMISSION_GRANTED) asking.grant(asking.getResources()); else asking.deny();
        asking = null;
    }
    private void driveDone(String status){
        runOnUiThread(()->{
            driveSource=null;
            if(!isDestroyed())web.evaluateJavascript("window.driveExportDone?.('"+status+"')",null);
        });
    }
    // Android's document picker gives access to just the file selected by the
    // user. Only the loopback CamViewer server receives the session cookie.
    private void copyToDocument(String source,Uri target) {
        HttpURLConnection c=null;
        try {
            c=(HttpURLConnection)new URL(source).openConnection();
            c.setInstanceFollowRedirects(false);
            c.setRequestProperty("Cookie",CookieManager.getInstance().getCookie(source));
            c.setConnectTimeout(10000);
            c.setReadTimeout(90000);
            if(c.getResponseCode()!=200 || c.getContentLengthLong()<=0)throw new IOException();
            long expected=c.getContentLengthLong(),written=0;
            try (InputStream in=c.getInputStream(); OutputStream out=getContentResolver().openOutputStream(target,"w")){
                if(out==null)throw new IOException();
                byte[] chunk=new byte[131072];
                for(int n;(n=in.read(chunk))!=-1;){out.write(chunk,0,n);written+=n;}
                if(written!=expected)throw new IOException();
            }
            driveDone("saved");
        } catch(Exception e){driveDone("error");}
        finally{if(c!=null)c.disconnect();}
    }
    /** Copy a snapshot or recording to the phone's Downloads. */
    private void save(String url, String name, String type) {
        String said;
        try {
            HttpURLConnection c = (HttpURLConnection) new URL(url).openConnection();
            c.setRequestProperty("Cookie", CookieManager.getInstance().getCookie(url));
            if (c.getResponseCode() != 200) throw new IOException();
            Uri item = null;
            OutputStream to;
            if (Build.VERSION.SDK_INT >= 29) {
                ContentValues v = new ContentValues();
                v.put(MediaStore.MediaColumns.DISPLAY_NAME, name);
                v.put(MediaStore.MediaColumns.MIME_TYPE, type);
                v.put(MediaStore.MediaColumns.IS_PENDING, 1);
                item = getContentResolver().insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, v);
                to = getContentResolver().openOutputStream(item);
                said = "Saved to Downloads";
            } else {
                File file = new File(getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS), name);
                to = new FileOutputStream(file);
                said = "Saved to " + file;
            }
            try (InputStream from = c.getInputStream(); OutputStream out = to) {
                byte[] b = new byte[65536];
                for (int n; (n = from.read(b)) > 0; ) out.write(b, 0, n);
            }
            if (item != null) {
                ContentValues v = new ContentValues();
                v.put(MediaStore.MediaColumns.IS_PENDING, 0);
                getContentResolver().update(item, v, null, null);
            }
        } catch (Exception e) { said = "The file could not be saved."; }
        final String text = said;
        runOnUiThread(() -> Toast.makeText(this, text, Toast.LENGTH_LONG).show());
    }
    // The camera is let go while the app is in the background; recordings are finished first.
    @Override protected void onStart() {
        super.onStart();
        started = true;
        web.onResume();
        MonitorService.visible=!locked;
        Engine.active(!locked || MonitorService.running());
        ask = locked;
    }
    @Override protected void onStop() {
        started = false;
        web.onPause();
        MonitorService.privateView=locks();
        MonitorService.visible=false;
        Engine.active(MonitorService.running());
        // Asking for the phone's own PIN can cover the app: that is not leaving it.
        if (locks() && !checking) lock(true);
        super.onStop(); Widget.refresh(this); }
    @Override protected void onDestroy() { root.removeAllViews(); web.destroy(); super.onDestroy(); }
    @Override public void onBackPressed() {
        if (locked) { moveTaskToBack(true); return; }
        if (full != null) { leaveFull(); return; }
        web.evaluateJavascript("(()=>{const d=[...document.querySelectorAll('dialog[open]')].pop();d?.close();return !!d})()", closed -> {
            if ("true".equals(closed)) return;
            if (web.canGoBack()) web.goBack(); else moveTaskToBack(true);
        });
    }
}
