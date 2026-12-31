package com.camviewer.app;

/** The Rust engine: it talks to the camera and serves the page inside this phone. */
final class Engine {
    static { System.loadLibrary("camviewer"); }
    /** Must come before the other calls: gives the engine this app's context and a private folder for the pairing. */
    private static native void prepare(android.content.Context app, String folder);
    private static boolean ready;
    private static android.content.Context context;
    static native void driveLogin(String nonce,String token);
    static boolean driveWifi(){
        android.net.ConnectivityManager network=context.getSystemService(android.net.ConnectivityManager.class);
        android.net.NetworkCapabilities caps=network.getNetworkCapabilities(network.getActiveNetwork());
        return caps!=null && caps.hasTransport(android.net.NetworkCapabilities.TRANSPORT_WIFI);
    }
    static com.google.android.gms.auth.api.identity.AuthorizationRequest driveRequest(String account){
        com.google.android.gms.auth.api.identity.AuthorizationRequest.Builder builder =
            com.google.android.gms.auth.api.identity.AuthorizationRequest.builder()
                .setRequestedScopes(java.util.Collections.singletonList(
                    new com.google.android.gms.common.api.Scope("https://www.googleapis.com/auth/drive.file")));
        if(account!=null)builder.setAccount(new android.accounts.Account(account,"com.google"));
        return builder.build();
    }
    // Only the native backup worker calls this, never the WebView or UI thread.
    static String driveToken(String account,String old){
        try {
            com.google.android.gms.auth.api.identity.AuthorizationClient client=
                com.google.android.gms.auth.api.identity.Identity.getAuthorizationClient(context);
            if(!old.isEmpty()){
                com.google.android.gms.tasks.Tasks.await(client.clearToken(
                    com.google.android.gms.auth.api.identity.ClearTokenRequest.builder().setToken(old).build()),
                    15,java.util.concurrent.TimeUnit.SECONDS);
            }
            com.google.android.gms.auth.api.identity.AuthorizationResult result =
                com.google.android.gms.tasks.Tasks.await(client.authorize(driveRequest(account)),30,java.util.concurrent.TimeUnit.SECONDS);
            if(!result.hasResolution())return result.getAccessToken();
        } catch(Exception unavailable) {}
        return null;
    }
    static String recordingRoots() {
        org.json.JSONArray roots = new org.json.JSONArray();
        roots.put(context.getFilesDir().getAbsolutePath());
        for (java.io.File volume : context.getExternalFilesDirs(null)) {
            if (volume != null && volume.canWrite()) roots.put(volume.getAbsolutePath());
        }
        return roots.toString();
    }
    static synchronized void ready(android.content.Context c) {
        context = c.getApplicationContext();
        if (!ready) prepare(context, c.getFilesDir().getPath());
        ready = true;
    }
    /** Returns the page's address, or null if it could not start. */
    static native String start(String folder);
    static native void active(boolean on);
    static void notifyEvent(String camera,String what,byte[] jpeg) { MonitorService.event(camera,what,jpeg); }
    /** Save one camera picture as still.mp4 in `out`. Returns null, or what went wrong. */
    static native String still(String folder, String out);
    /** Seal the saved V380 login with a key that never leaves this phone's key store. The engine calls these two. */
    static byte[] seal(byte[] plain) throws Exception {
        javax.crypto.Cipher c = javax.crypto.Cipher.getInstance("AES/GCM/NoPadding");
        c.init(javax.crypto.Cipher.ENCRYPT_MODE, key());
        byte[] nonce = c.getIV(), sealed = c.doFinal(plain), out = java.util.Arrays.copyOf(nonce, nonce.length + sealed.length);
        System.arraycopy(sealed, 0, out, nonce.length, sealed.length);
        return out;
    }
    static byte[] open(byte[] sealed) throws Exception {
        javax.crypto.Cipher c = javax.crypto.Cipher.getInstance("AES/GCM/NoPadding");
        c.init(javax.crypto.Cipher.DECRYPT_MODE, key(), new javax.crypto.spec.GCMParameterSpec(128, sealed, 0, 12));
        return c.doFinal(sealed, 12, sealed.length - 12);
    }
    private static synchronized java.security.Key key() throws Exception {
        java.security.KeyStore store = java.security.KeyStore.getInstance("AndroidKeyStore");
        store.load(null);
        java.security.Key k = store.getKey("v380-login", null);
        if (k != null) return k;
        javax.crypto.KeyGenerator g = javax.crypto.KeyGenerator.getInstance("AES", "AndroidKeyStore");
        g.init(new android.security.keystore.KeyGenParameterSpec.Builder("v380-login", 3)      // encrypt and decrypt
            .setBlockModes("GCM").setEncryptionPaddings("NoPadding").setKeySize(256).build());
        return g.generateKey();
    }
    /** Where the settings and recordings are kept. */
    static java.io.File folder(android.content.Context c) {
        java.io.File f = c.getExternalFilesDir(null);
        return f != null ? f : c.getFilesDir();
    }
}
