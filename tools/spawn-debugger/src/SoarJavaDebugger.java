import java.io.File;
import java.util.ArrayList;
import java.util.List;

/**
 * Stands in for the Soar Java Debugger's jar, so that an application's
 * {@code Agent::SpawnDebugger} starts the new Soar Debugger instead.
 *
 * <p>SpawnDebugger always runs {@code java -jar SoarJavaDebugger.jar -remote
 * -port N -agent NAME}. This jar finds the Soar Debugger program, starts it
 * with the same options and exits. The debugger attaches to the kernel at
 * that port, shows that agent and names its connection "java-debugger", which
 * is what the application waits for.
 *
 * <p>The program is looked for in this order: the SOAR_DEBUGGER environment
 * variable (or the soar.debugger system property), next to this jar, the
 * places the installers put it, and the PATH.
 */
public final class SoarJavaDebugger {
    private static final String PROGRAM = "soar-debugger-app";

    private SoarJavaDebugger() {}

    public static void main(String[] args) {
        File program = findProgram();
        if (program == null) {
            fail("Could not find the Soar Debugger (" + PROGRAM + "). Install it, or set "
                    + "SOAR_DEBUGGER to the full path of its program.");
            return;
        }
        List<String> command = new ArrayList<String>();
        command.add(program.getPath());
        for (String a : args) {
            command.add(a);
        }
        try {
            File nul = new File(isWindows() ? "NUL" : "/dev/null");
            new ProcessBuilder(command)
                    .redirectInput(ProcessBuilder.Redirect.from(nul))
                    .redirectOutput(ProcessBuilder.Redirect.appendTo(nul))
                    .redirectError(ProcessBuilder.Redirect.appendTo(nul))
                    .start();
            System.err.println("Started " + join(command));
        } catch (Exception e) {
            fail("Could not start " + program + ": " + e.getMessage());
        }
    }

    private static File findProgram() {
        List<File> candidates = new ArrayList<File>();
        String exe = isWindows() ? PROGRAM + ".exe" : PROGRAM;

        String given = System.getProperty("soar.debugger");
        if (given == null || given.isEmpty()) {
            given = System.getenv("SOAR_DEBUGGER");
        }
        if (given != null && !given.isEmpty()) {
            File f = new File(given);
            // A folder holding the program is fine too.
            return f.isDirectory() ? existing(new File(f, exe)) : existing(f);
        }

        File jarDir = jarFolder();
        if (jarDir != null) {
            candidates.add(new File(jarDir, exe));
            // Linux packages: /usr/lib/Soar Debugger/ and /usr/bin/.
            candidates.add(new File(new File(jarDir.getParentFile().getParentFile(), "bin"), exe));
            // macOS: Contents/Resources/ and Contents/MacOS/.
            candidates.add(new File(new File(jarDir.getParentFile(), "MacOS"), exe));
        }
        String home = System.getProperty("user.home", "");
        if (isWindows()) {
            for (String var : new String[] {"LOCALAPPDATA", "ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"}) {
                String dir = System.getenv(var);
                if (dir != null) {
                    candidates.add(new File(new File(dir, "Soar Debugger"), exe));
                }
            }
        } else if (System.getProperty("os.name", "").toLowerCase().contains("mac")) {
            candidates.add(new File("/Applications/Soar Debugger.app/Contents/MacOS/" + exe));
            candidates.add(new File(home, "Applications/Soar Debugger.app/Contents/MacOS/" + exe));
        } else {
            candidates.add(new File("/usr/bin/" + exe));
            candidates.add(new File("/usr/local/bin/" + exe));
            candidates.add(new File(home, ".local/bin/" + exe));
        }
        String path = System.getenv("PATH");
        if (path != null) {
            for (String dir : path.split(File.pathSeparator)) {
                if (!dir.isEmpty()) {
                    candidates.add(new File(dir, exe));
                }
            }
        }
        for (File f : candidates) {
            if (existing(f) != null) {
                return f;
            }
        }
        return null;
    }

    private static File existing(File f) {
        return f != null && f.isFile() ? f : null;
    }

    private static File jarFolder() {
        try {
            File jar = new File(SoarJavaDebugger.class.getProtectionDomain().getCodeSource().getLocation().toURI());
            File dir = jar.isFile() ? jar.getParentFile() : jar;
            return dir != null && dir.getParentFile() != null && dir.getParentFile().getParentFile() != null
                    ? dir
                    : null;
        } catch (Exception e) {
            return null;
        }
    }

    private static boolean isWindows() {
        return System.getProperty("os.name", "").toLowerCase().startsWith("windows");
    }

    private static String join(List<String> parts) {
        StringBuilder b = new StringBuilder();
        for (String p : parts) {
            if (b.length() > 0) {
                b.append(' ');
            }
            b.append(p.contains(" ") ? "\"" + p + "\"" : p);
        }
        return b.toString();
    }

    private static void fail(String message) {
        System.err.println("SoarJavaDebugger: " + message);
        try {
            if (!java.awt.GraphicsEnvironment.isHeadless()) {
                javax.swing.JOptionPane.showMessageDialog(null, message, "Soar Debugger",
                        javax.swing.JOptionPane.ERROR_MESSAGE);
            }
        } catch (Throwable t) {
            // No display: the message on stderr is all there is.
        }
        System.exit(1);
    }
}
