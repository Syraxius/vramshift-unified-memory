using System;
using System.IO;
using System.Linq;
using System.Collections.Generic;
using System.Security.Cryptography;
using System.Web.Script.Serialization;
using System.Windows.Forms;
using Microsoft.Win32;

// Each version is immutable. The per-user sharing preference lives outside it.
// The user catalog, logs and third-party programs live outside this tree.
class Setup
{
    public sealed class Package
    {
        public string version { get; set; }
        public Dictionary<string,string> files { get; set; }
    }
#if !BUNDLED
    static readonly string Source = AppDomain.CurrentDomain.BaseDirectory;
#endif
    static readonly string Id = Identity.Hash.Substring(0, 16);
    const string InstalledApps = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\VRAMShift";
    const string Product = "VRAMShift Unified Memory";

    static string Digest(string file)
    {
        using (var sha = SHA256.Create())
        using (var input = File.OpenRead(file))
            return BitConverter.ToString(sha.ComputeHash(input)).Replace("-", "").ToLowerInvariant();
    }

    static Dictionary<string,string> Inventory(string path)
    {
        var manifest = Path.Combine(path, "manifest.json");
        if (Digest(manifest) != Identity.Hash) throw new InvalidDataException("Unexpected package manifest.");
        var files = new JavaScriptSerializer().Deserialize<Package>(File.ReadAllText(manifest)).files;
        files.Add("manifest.json", Identity.Hash);
        foreach (var entry in files)
        {
            string file = Path.GetFullPath(Path.Combine(path, entry.Key));
            if (!file.StartsWith(path.TrimEnd('\\') + "\\", StringComparison.OrdinalIgnoreCase) ||
                Digest(file) != entry.Value) throw new InvalidDataException("Failed file check for " + entry.Key);
        }
        return files;
    }

#if BUNDLED
    // The installer carries the portable archive as data. Never run its Setup.exe.
    static void Extract(string stage)
    {
        using (var input = typeof(Setup).Assembly.GetManifestResourceStream("portable.zip"))
        using (var zip = new System.IO.Compression.ZipArchive(input))
        {
            foreach (var item in zip.Entries)
            {
                if (item.FullName == "Setup.exe") continue;
                var target = Path.GetFullPath(Path.Combine(stage, item.FullName));
                if (!target.StartsWith(stage + "\\", StringComparison.OrdinalIgnoreCase) ||
                    item.FullName.Contains(":") || item.Name.Length == 0)
                    throw new InvalidDataException("Unexpected archive path.");
                Directory.CreateDirectory(Path.GetDirectoryName(target));
                using (var source = item.Open())
                using (var dest = new FileStream(target, FileMode.CreateNew, FileAccess.Write))
                    source.CopyTo(dest);
            }
            var files = Inventory(stage);
            if (files.Count != zip.Entries.Count - 1 || zip.GetEntry("Setup.exe") == null)
                throw new InvalidDataException("Unexpected archive contents.");
        }
    }
#endif

    static void Install(string folder)
    {
#if !BUNDLED
        var files = Inventory(Source);
#endif
        if (!Directory.Exists(folder))
        {
            string stage = folder + "." + Guid.NewGuid().ToString("N");
            Directory.CreateDirectory(stage);
            try
            {
#if BUNDLED
                Extract(stage);
#else
                foreach (var file in files.Keys)
                {
                    string target = Path.Combine(stage, file);
                    Directory.CreateDirectory(Path.GetDirectoryName(target));
                    File.Copy(Path.Combine(Source, file), target);
                }
                Inventory(stage);
#endif
                Directory.Move(stage, folder);
            }
            finally
            {
                if (Directory.Exists(stage)) Directory.Delete(stage, true);
            }
        }
        Inventory(folder);
    }

    // Keep one entry for the active version. The downloaded installer can be
    // discarded and the verified application directory stays immutable.
    static void Register(string key, string cache, string folder)
    {
        string source = typeof(Setup).Assembly.Location;
        string helper = Path.Combine(cache, "Uninstall.exe");
        Directory.CreateDirectory(cache);
        if (!String.Equals(source, helper, StringComparison.OrdinalIgnoreCase))
        {
            string temp = helper + "." + Guid.NewGuid().ToString("N");
            try
            {
                File.Copy(source, temp);
                if (Digest(temp) != Digest(source)) throw new InvalidDataException("Installer copy failed.");
                if (File.Exists(helper)) File.Replace(temp, helper, null);
                else File.Move(temp, helper);
            }
            finally { File.Delete(temp); }
        }
        var manifest = Path.Combine(folder, "manifest.json");
        var package = new JavaScriptSerializer().Deserialize<Package>(File.ReadAllText(manifest));
        long size = package.files.Keys.Sum(name => new FileInfo(Path.Combine(folder, name)).Length)
            + new FileInfo(manifest).Length + new FileInfo(helper).Length;
        using (var entry = Registry.CurrentUser.CreateSubKey(key))
        {
            entry.SetValue("DisplayName", Product);
            entry.SetValue("DisplayVersion", package.version);
            entry.SetValue("Publisher", "Syraxius");
            entry.SetValue("URLInfoAbout", "https://github.com/Syraxius/vramshift-unified-memory");
            entry.SetValue("InstallDate", DateTime.Now.ToString("yyyyMMdd", System.Globalization.CultureInfo.InvariantCulture));
            entry.SetValue("InstallLocation", folder);
            entry.SetValue("DisplayIcon", "\"" + Path.Combine(folder, "VRAMShift.exe") + "\",0");
            entry.SetValue("EstimatedSize", checked((int)((size + 1023) / 1024)));
            entry.SetValue("NoModify", 1);
            entry.SetValue("NoRepair", 1);
            entry.SetValue("UninstallString", "\"" + helper + "\" --uninstall");
            entry.SetValue("QuietUninstallString", "\"" + helper + "\" --uninstall-quiet");
        }
    }

    static bool Registered(string key, string folder)
    {
        using (var entry = Registry.CurrentUser.OpenSubKey(key))
            return entry != null && String.Equals(entry.GetValue("InstallLocation") as string,
                folder, StringComparison.OrdinalIgnoreCase);
    }

    static void Unregister(string key, string cache, string folder)
    {
        if (!Registered(key, folder)) return;
        Registry.CurrentUser.DeleteSubKey(key);
        string helper = Path.Combine(cache, "Uninstall.exe");
        // Windows can keep a running executable mapped until it exits. Only
        // retire our own cached copy. Never remove the user's download.
        try
        {
            if (String.Equals(typeof(Setup).Assembly.Location, helper, StringComparison.OrdinalIgnoreCase))
            {
                string temp = Path.Combine(Path.GetTempPath(), "VRAMShift-" + Guid.NewGuid().ToString("N") + ".tmp");
                File.Move(helper, temp);
                helper = temp;
            }
            File.Delete(helper);
        }
        catch (IOException) { }
        catch (UnauthorizedAccessException) { }
    }

    public sealed class SharingStatus
    {
        public object[] apps { get; set; }
        public bool enabled { get; set; }
        public bool this_install { get; set; }
    }

    public sealed class ControllerReply
    {
        public int protocol { get; set; }
        public SharingStatus result { get; set; }
    }

    static SharingStatus ReadStatus(string output)
    {
        var reply = new JavaScriptSerializer().Deserialize<ControllerReply>(output);
        if (reply == null || reply.protocol != 2 || reply.result == null || reply.result.apps == null)
            throw new InvalidDataException("Incompatible automatic sharing response.");
        return reply.result;
    }

    static void RunController(string folder, string command)
    {
        var start = new System.Diagnostics.ProcessStartInfo(Path.Combine(folder, "vramshiftctl.exe"), "auto " + command) {
            WorkingDirectory = folder, UseShellExecute = false, CreateNoWindow = true,
            RedirectStandardOutput = true
        };
        using (var process = System.Diagnostics.Process.Start(start))
        {
            var output = process.StandardOutput.ReadToEnd();
            process.WaitForExit();
            if (process.ExitCode == 0)
            {
                var status = ReadStatus(output);
                if (status.apps.Length != 0)
                    throw new InvalidOperationException("Close the CUDA apps using VRAMShift and try uninstalling again.");
                if (command == "status" && status.enabled && !status.this_install)
                    throw new InvalidOperationException("Another VRAMShift version is active. Check automatic sharing first.");
                return;
            }
            throw new InvalidOperationException("Could not check automatic sharing. Turn it off from VRAMShift and try again.");
        }
    }

    static void StopSharing(string folder)
    {
        string dll = Path.Combine(folder, "build", "nvsb-apps.dll");
        string home = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "vramshift-auto");
        var paths = new[] { "enabled", "login" }.Select(name => Path.Combine(home, name))
            .Where(File.Exists).Select(File.ReadAllText).ToArray();
        if (!paths.Contains(dll, StringComparer.OrdinalIgnoreCase)) return;
        if (paths.Any(p => !String.Equals(p, dll, StringComparison.OrdinalIgnoreCase)))
            throw new InvalidOperationException("Multiple sharing configurations found. Turn off automatic sharing first.");
        RunController(folder, "status");
        RunController(folder, "disable");
    }

    static Dictionary<string,string> CheckRemovable(string folder)
    {
        var files = Inventory(folder);
        // Check the whole payload before changing sharing or deleting files.
        try
        {
            foreach (var file in files.Keys)
                using (File.Open(Path.Combine(folder, file), FileMode.Open, FileAccess.ReadWrite, FileShare.None)) { }
        }
        catch (IOException)
        {
            throw new InvalidOperationException("Quit VRAMShift from the tray and close its CUDA apps, then try again.");
        }
        return files;
    }

    static void Uninstall(string folder)
    {
        var autoDll = Path.Combine(folder, "build", "nvsb-apps.dll");
        var autoHome = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "vramshift-auto");
        if (String.Equals(Environment.GetEnvironmentVariable("CUDA_INJECTION64_PATH", EnvironmentVariableTarget.User),
                          autoDll, StringComparison.OrdinalIgnoreCase) ||
            new[] { "enabled", "login" }.Any(name => File.Exists(Path.Combine(autoHome, name)) &&
                String.Equals(File.ReadAllText(Path.Combine(autoHome, name)), autoDll, StringComparison.OrdinalIgnoreCase)))
            throw new InvalidOperationException("Turn off Automatic in VRAMShift and close its CUDA apps before removing this version.");
        var files = CheckRemovable(folder);
        var parents = new HashSet<string>();
        foreach (var file in files.Keys)
        {
            string path = Path.Combine(folder, file);
            File.Delete(path);
            for (var parent = Path.GetDirectoryName(path); parent != folder; parent = Path.GetDirectoryName(parent))
                parents.Add(parent);
        }
        foreach (string parent in parents.OrderByDescending(x => x.Length))
            if (!Directory.EnumerateFileSystemEntries(parent).Any()) Directory.Delete(parent);
        if (!Directory.EnumerateFileSystemEntries(folder).Any()) Directory.Delete(folder);
    }

    static string Shortcut(string path, string folder = null)
    {
        dynamic shell = Activator.CreateInstance(Type.GetTypeFromProgID("WScript.Shell"));
        dynamic link = shell.CreateShortcut(path);
        if (folder != null)
        {
            link.TargetPath = Path.Combine(folder, "VRAMShift.exe");
            link.Description = "VRAMShift Unified Memory";
            link.WorkingDirectory = folder;
            link.Arguments = "";
            link.Save();
        }
        return (string)link.TargetPath;
    }

    // Replace only an earlier installer shortcut pointing into our own versions directory.
    static void PublishShortcut(string folder, string shortcut, string legacy)
    {
        Shortcut(shortcut, folder);
        if (!File.Exists(legacy)) return;
        string target = Shortcut(legacy);
        if (String.IsNullOrEmpty(target) || !Path.IsPathRooted(target)) return;
        string oldFolder = Path.GetDirectoryName(target);
        if (String.Equals(Path.GetFileName(target), "VRAMShift.exe", StringComparison.OrdinalIgnoreCase)
            && String.Equals(Path.GetDirectoryName(oldFolder), Path.GetDirectoryName(folder), StringComparison.OrdinalIgnoreCase)
            && File.Exists(Path.Combine(oldFolder, "manifest.json")))
            File.Delete(legacy);
    }

    static void Remove(string folder, string shortcut)
    {
        Uninstall(folder);
        if (File.Exists(shortcut) && String.Equals(Shortcut(shortcut), Path.Combine(folder, "VRAMShift.exe"),
                StringComparison.OrdinalIgnoreCase))
            File.Delete(shortcut);
    }

    [STAThread]
    static int Main(string[] args)
    {
        bool test = args.SequenceEqual(new[] { "--test" });
        bool install = args.SequenceEqual(new[] { "--install" });
        bool remove = args.SequenceEqual(new[] { "--remove" });
        bool quiet = args.SequenceEqual(new[] { "--uninstall-quiet" });
        bool uninstall = quiet || args.SequenceEqual(new[] { "--uninstall" });
        bool silent = test || install || remove || quiet;
        if (args.Length != 0 && !silent && !uninstall) return 2;
        try
        {
            string local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
            string root = test ? Path.Combine(Path.GetTempPath(), "vramshift-" + Guid.NewGuid().ToString("N")) :
                Path.Combine(local, Directory.Exists(Path.Combine(local, "NVSwitchboard")) ? "NVSwitchboard" : "VRAMShift", "versions");
            string folder = Path.Combine(root, Id);
            string cache = Path.Combine(test ? root : Path.GetDirectoryName(root), "setup");
            if (test)
            {
                var simulated = ReadStatus(@"{""protocol"":2,""result"":{""apps"":[],""enabled"":true,""this_install"":true}}");
                if (!simulated.enabled || !simulated.this_install || simulated.apps.Length != 0) return 1;
                try { ReadStatus(@"{""protocol"":1,""result"":{""apps"":[]}}"); return 1; }
                catch (InvalidDataException) { }
                // Exercise both version slots with the same verified payload.
                string second = Path.Combine(root, "second");
                string preview = Path.Combine(root, "preview.lnk");
                string catalog = Path.Combine(root, "apps.xml");
                Install(folder);
                if (File.Exists(catalog)) return 1;
                File.WriteAllText(catalog, "test");
                string legacy = Path.Combine(root, "old.lnk");
                Shortcut(legacy, folder);
                Install(second);
                PublishShortcut(second, preview, legacy);
                if (File.Exists(legacy)) return 1;
                Shortcut(legacy, root);
                PublishShortcut(second, preview, legacy);
                if (!File.Exists(legacy)) return 1;
                File.Delete(legacy);
                if (Shortcut(preview) != Path.Combine(second, "VRAMShift.exe")) return 1;
                string key = @"Software\VRAMShift-Setup-Test-" + Guid.NewGuid().ToString("N");
                try
                {
                    Register(key, cache, second);
                    Register(key, cache, folder);
                    Unregister(key, cache, second);
                    string helper = Path.Combine(cache, "Uninstall.exe");
                    if (!Registered(key, folder) || Digest(helper) != Digest(typeof(Setup).Assembly.Location)) return 1;
                    using (var entry = Registry.CurrentUser.OpenSubKey(key))
                    {
                        if ((string)entry.GetValue("DisplayName") != Product ||
                            (string)entry.GetValue("UninstallString") != "\"" + helper + "\" --uninstall" ||
                            (string)entry.GetValue("QuietUninstallString") != "\"" + helper + "\" --uninstall-quiet") return 1;
                    }
                    Unregister(key, cache, folder);
                    if (Registered(key, folder) || File.Exists(helper)) return 1;
                    Directory.Delete(cache);
                }
                finally { Registry.CurrentUser.DeleteSubKey(key, false); }
                Install(folder);
                Shortcut(preview, folder);
                Remove(second, preview);
                if (Directory.Exists(second) || Shortcut(preview) != Path.Combine(folder, "VRAMShift.exe")) return 1;
                string extra = Path.Combine(folder, "local.txt");
                File.WriteAllText(extra, "preserve");
                Remove(folder, preview);
                if (File.Exists(preview) || File.ReadAllText(extra) != "preserve" || File.ReadAllText(catalog) != "test") return 1;
                File.Delete(extra);
                Directory.Delete(folder);
                File.Delete(catalog);
                Directory.Delete(root);
                return 0;
            }
            if (uninstall)
            {
                if (!Registered(InstalledApps, folder))
                    throw new InvalidOperationException("The active version changed. Reopen Installed apps to uninstall it.");
                if (!quiet && MessageBox.Show("Uninstall VRAMShift Unified Memory for this account?\n\n" +
                    "This turns off automatic sharing for this version. Your models and settings will be kept.",
                    "Uninstall " + Product, MessageBoxButtons.OKCancel, MessageBoxIcon.Question) != DialogResult.OK)
                    return 0;
                if (Directory.Exists(folder))
                {
                    CheckRemovable(folder);
                    StopSharing(folder);
                }
            }
            var choice = install ? DialogResult.Yes : remove || uninstall ? DialogResult.No :
#if BUNDLED
                MessageBox.Show("Install and open VRAMShift Unified Memory for this user?\n\n" +
                "Finish GPU jobs and quit VRAMShift first. Your settings and models will be kept.\n\n" +
                "On first launch, VRAMShift checks your GPU before turning on sharing. If you turned sharing off, it stays off.",
                "Install VRAMShift Unified Memory", MessageBoxButtons.OKCancel, MessageBoxIcon.Information);
            if (choice == DialogResult.OK) choice = DialogResult.Yes;
#else
                MessageBox.Show("Install or activate this version for the current user?\n\n" +
                "Yes   Install and add a Start menu shortcut\nNo    Remove only this version\nCancel   Leave everything unchanged\n\n" +
                "On first launch, VRAMShift checks your GPU before turning on sharing. If you turned sharing off, it stays off.\n" +
                "Close the tray and its apps before changing versions. Your settings are kept.",
                "VRAMShift Unified Memory development build", MessageBoxButtons.YesNoCancel);
#endif
            if (choice == DialogResult.Cancel) return 0;
            var programs = Environment.GetFolderPath(Environment.SpecialFolder.Programs);
            var shortcut = Path.Combine(programs, "VRAMShift Unified Memory Preview.lnk");
            if (choice == DialogResult.Yes)
            {
                Install(folder);
                Register(InstalledApps, cache, folder);
                PublishShortcut(folder, shortcut, Path.Combine(programs, "VRAMShift Preview.lnk"));
                if (!silent)
                {
                    // Launch only the installed, verified desktop. Automated installs
                    // stay silent so headless clients can run their own idle check.
                    try
                    {
                        System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo {
                            FileName = Path.Combine(folder, "VRAMShift.exe"),
                            WorkingDirectory = folder,
                            UseShellExecute = false
                        });
                    }
                    catch (Exception)
                    {
                        MessageBox.Show("Installation complete. Open VRAMShift Unified Memory Preview from Start to check your GPU.");
                    }
                }
            }
            else
            {
                if (Directory.Exists(folder)) Remove(folder, shortcut);
                Unregister(InstalledApps, cache, folder);
                if (!silent) MessageBox.Show("Removed this version. Your settings were kept.");
            }
            return 0;
        }
        catch (Exception e)
        {
            if (!silent) MessageBox.Show(e.Message, "VRAMShift Unified Memory setup");
            return 1;
        }
    }
}
