package vioptra;

import android.net.LocalServerSocket;
import android.net.LocalSocket;
import android.os.Looper;

import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.nio.charset.StandardCharsets;
import java.util.Map;

/** The USB side: runs on the phone through app_process, started over ADB; nothing is installed. */
public final class Server {
    public static void main(String[] args) {
        int code = 0;
        try {
            Looper.prepareMainLooper();
            Map<String, String> o = Session.parse(String.join(" ", args));
            LocalSocket s = accept(o.get("socket"));
            BufferedReader in = new BufferedReader(new InputStreamReader(s.getInputStream(), StandardCharsets.UTF_8));
            String problem = new Session(in, s.getOutputStream(), () -> {
                s.shutdownInput(); // close() alone would leave a blocked read waiting
                s.shutdownOutput();
                s.close();
            }).run(ShellContext.cameraManager(), o);
            if (problem != null) {
                throw new IllegalStateException(problem);
            }
        } catch (Throwable t) {
            System.out.println("error: " + t);
            code = 1;
        }
        System.exit(code); // also ends the camera and binder threads
    }

    private static LocalSocket accept(String name) throws Exception {
        Thread giveUp = new Thread(() -> {
            try {
                Thread.sleep(15000);
                System.out.println("error: the PC did not connect");
                System.exit(1);
            } catch (InterruptedException e) {
                // connected
            }
        });
        giveUp.start();
        try (LocalServerSocket listen = new LocalServerSocket(name)) {
            return listen.accept();
        } finally {
            giveUp.interrupt();
        }
    }
}
