package vioptra;

import android.annotation.SuppressLint;
import android.content.AttributionSource;
import android.content.Context;
import android.content.ContextWrapper;
import android.hardware.camera2.CameraManager;
import android.os.Process;

import java.lang.reflect.Constructor;
import java.lang.reflect.Field;

/**
 * Lets a plain shell process use the camera service as the "com.android.shell" package.
 * The technique comes from scrcpy (Apache-2.0), see NOTICE.
 */
@SuppressLint({"PrivateApi", "SoonBlockedPrivateApi", "BlockedPrivateApi"})
final class ShellContext extends ContextWrapper {
    private static final String PACKAGE = "com.android.shell";

    private ShellContext(Context base) {
        super(base);
    }

    static CameraManager cameraManager() throws ReflectiveOperationException {
        Class<?> cls = Class.forName("android.app.ActivityThread");
        Constructor<?> ctor = cls.getDeclaredConstructor();
        ctor.setAccessible(true);
        Object thread = ctor.newInstance();
        field(cls, "sCurrentActivityThread").set(null, thread);
        field(cls, "mSystemThread").setBoolean(thread, true);
        try {
            // Some Samsung builds need this before a system context can be made.
            Constructor<?> c = Class.forName("android.app.ConfigurationController")
                    .getDeclaredConstructor(Class.forName("android.app.ActivityThreadInternal"));
            c.setAccessible(true);
            field(cls, "mConfigurationController").set(thread, c.newInstance(thread));
        } catch (ReflectiveOperationException e) {
            // not every version has it
        }
        Context system = (Context) cls.getDeclaredMethod("getSystemContext").invoke(thread);
        Constructor<CameraManager> m = CameraManager.class.getDeclaredConstructor(Context.class);
        return m.newInstance(new ShellContext(system));
    }

    private static Field field(Class<?> c, String name) throws NoSuchFieldException {
        Field f = c.getDeclaredField(name);
        f.setAccessible(true);
        return f;
    }

    @Override
    public String getPackageName() {
        return PACKAGE;
    }

    @Override
    public String getOpPackageName() {
        return PACKAGE;
    }

    @Override
    public AttributionSource getAttributionSource() {
        return new AttributionSource.Builder(Process.SHELL_UID).setPackageName(PACKAGE).build();
    }

    @Override
    public int getDeviceId() {
        return 0;
    }

    @Override
    public Context getApplicationContext() {
        return this;
    }
}
