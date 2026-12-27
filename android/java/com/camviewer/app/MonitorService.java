package com.camviewer.app;

import android.app.*;
import android.content.*;
import android.graphics.*;
import android.os.IBinder;

/** Keeps the Rust camera connection alive only while monitoring is requested. */
public final class MonitorService extends Service {
    private static final int RUNNING=700;
    private static final String STATUS="monitor", EVENTS="events";
    private static volatile MonitorService live;
    static volatile boolean visible;
    static volatile boolean privateView;
    static boolean running() { return live!=null; }
    private static PendingIntent open(Context c,String page) {
        Intent i=new Intent(c,MainActivity.class).setAction(MainActivity.OPEN+page);
        return PendingIntent.getActivity(c,page.hashCode(),i,PendingIntent.FLAG_IMMUTABLE|PendingIntent.FLAG_UPDATE_CURRENT);
    }
    @Override public void onCreate() {
        super.onCreate();
        NotificationManager mgr=getSystemService(NotificationManager.class);
        mgr.createNotificationChannel(new NotificationChannel(STATUS,"Monitoring",NotificationManager.IMPORTANCE_LOW));
        mgr.createNotificationChannel(new NotificationChannel(EVENTS,"Camera events",NotificationManager.IMPORTANCE_HIGH));
        PendingIntent stop=PendingIntent.getService(this,1,new Intent(this,MonitorService.class).setAction("stop"),PendingIntent.FLAG_IMMUTABLE);
        startForeground(RUNNING,new Notification.Builder(this,STATUS).setSmallIcon(R.mipmap.icon)
            .setContentTitle("CamViewer monitoring").setContentText("Camera connections are active")
            .setContentIntent(open(this,"live")).setOngoing(true)
            .addAction(new Notification.Action.Builder(null,"Stop monitoring",stop).build()).build());
        live=this;
        Engine.active(true);
    }
    @Override public int onStartCommand(Intent intent,int flags,int id) {
        if(intent!=null && "stop".equals(intent.getAction())) stopSelf();
        return START_NOT_STICKY;
    }
    @Override public void onDestroy() {
        live=null;
        if(!visible) Engine.active(false);
        super.onDestroy();
    }
    @Override public IBinder onBind(Intent intent) {return null;}
    static void event(String camera,String what,byte[] bytes) {
        MonitorService c=live;
        if(c==null)return;
        Notification.Builder b=new Notification.Builder(c,EVENTS).setSmallIcon(R.mipmap.icon)
            .setContentTitle(camera).setContentText(what).setVisibility(Notification.VISIBILITY_PRIVATE)
            .setAutoCancel(true).setContentIntent(open(c,"events"))
            .addAction(new Notification.Action.Builder(null,"Live view",open(c,"live")).build())
            .addAction(new Notification.Action.Builder(null,"Events",open(c,"events")).build());
        if(bytes.length>0 && !privateView) {
            Bitmap photo=BitmapFactory.decodeByteArray(bytes,0,bytes.length);
            if(photo!=null)b.setLargeIcon(photo).setStyle(new Notification.BigPictureStyle().bigPicture(photo).setSummaryText(what));
        }
        c.getSystemService(NotificationManager.class).notify(camera,701,b.build());
    }
}
