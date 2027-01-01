// Windows-only helper embedded by NSIS. Compiled with the inbox .NET Framework compiler.
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using Microsoft.Win32;
#if TESTING && FILE_REGISTRY
using Registry = TestRegistry;
#endif

internal sealed class InstallTransaction
{
    const string Docs = @"RustXmind-docs\";
    const string Marker = Docs + ".owner";
    const string Format = "RustXmind-install-v3";
    const string RegistryOwner = "RustXmindOwner";
    const string Receipt = "cleanup.txt";
    const string Desktop = "@desktop.lnk";
    const string Menu = "@menu.lnk";
    const string RemoveLink = "@uninstall.lnk";
    static readonly string[] Payload = {
        "rust-xmind.exe", "Uninstall.exe", Docs + "README.md", Docs + "README.zh-CN.md",
        Docs + "LICENSE", Docs + "THIRD_PARTY_NOTICES.md", Docs + "THIRD_PARTY_LICENSES.txt",
        Docs + @"vendor\PATCHES.md"
    };

    readonly string root, stage, version, active, finished, desktop, menu, appKey, uninstallKey;
    readonly bool remove, portable, wantDesktop;
    [Flags]
    enum OwnedDirectory { Root = 1, Documents = 2, Vendor = 4, Menu = 8 }
    OwnedDirectory ownedDirectories;
    readonly Dictionary<string, string> before = new Dictionary<string, string>();
    readonly Dictionary<string, string> after = new Dictionary<string, string>();
    readonly List<Action> undoSettings = new List<Action>();
    readonly List<string> createdDirs = new List<string>();
    readonly HashSet<string> added = new HashSet<string>();
    readonly Dictionary<string, string> backup = new Dictionary<string, string>();
    readonly Dictionary<string, string> copies = new Dictionary<string, string>();

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool CreateDirectory(string path, IntPtr attributes);

    InstallTransaction(string[] args)
    {
        root = Path.GetFullPath(args[1]).TrimEnd('\\');
        Check(root.Length > 3 && Path.IsPathRooted(root), "Invalid installation directory");
        active = Path.Combine(root, ".rustxmind-rollback");
        finished = Path.Combine(root, ".rustxmind-cleanup");
        remove = args[0] == "remove";
        stage = args[2];
        version = args[3];
        portable = remove ? File.Exists(Target("portable.flag")) : args[4] == "portable";
        wantDesktop = args[4] == "desktop";
#if TESTING
        // Never touch real shortcuts or application keys in the test build.
        desktop = Path.Combine(root, "test-desktop");
        menu = Path.Combine(root, "test-menu");
        string key = @"Software\RustXmind-Test-" + new DirectoryInfo(root).Name;
        appKey = key + "-App";
        uninstallKey = key + "-Uninstall";
#else
        desktop = Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory);
        menu = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Programs), "RustXmind");
        appKey = @"Software\RustXMind";
        uninstallKey = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\RustXMind";
#endif
    }

    static void Check(bool ok, string message)
    {
        if (!ok) throw new IOException(message);
    }

    static string Digest(Stream stream)
    {
        using (var sha = SHA256.Create())
            return BitConverter.ToString(sha.ComputeHash(stream)).Replace("-", "");
    }

    static string Hash(string path)
    {
        Check((File.GetAttributes(path) & FileAttributes.ReparsePoint) == 0, "Linked file: " + path);
        using (var file = File.OpenRead(path)) return Digest(file);
    }

    static bool RegularDirectory(string path)
    {
        FileAttributes attributes;
        try { attributes = File.GetAttributes(path.TrimEnd('\\')); }
        catch (FileNotFoundException) { return true; }
        catch (DirectoryNotFoundException) { return true; }
        return (attributes & (FileAttributes.Directory | FileAttributes.ReparsePoint)) == FileAttributes.Directory;
    }

    static void CheckDirectory(string path)
    {
        Check(RegularDirectory(path), "Invalid or linked directory: " + path);
    }

    string Target(string name)
    {
        if (name == Desktop) return Path.Combine(desktop, "RustXmind.lnk");
        if (name == Menu || name == RemoveLink) CheckDirectory(menu);
        if (name == Menu) return Path.Combine(menu, "RustXmind.lnk");
        if (name == RemoveLink) return Path.Combine(menu, "卸载.lnk");
        return Path.Combine(root, name);
    }

    IEnumerable<string> Names(bool link)
    {
        foreach (string name in Payload) yield return name;
        if (portable) yield return "portable.flag";
        else {
            yield return Menu;
            yield return RemoveLink;
            if (link) yield return Desktop;
        }
    }

    static bool Shortcut(string name)
    {
        return name == Desktop || name == Menu || name == RemoveLink;
    }

    string OwnerHeader(bool link)
    {
        return Format + "|" + (portable ? "portable" : link ? "desktop" : "normal");
    }

    // A dash is an explicitly unmanaged shortcut, never a wildcard for a core file.
    string Owner(Dictionary<string, string> files, bool link)
    {
        return OwnerHeader(link) + "\n" +
            String.Join("\n", Names(link).Select(n =>
                (Shortcut(n) && !files.ContainsKey(n) ? "-" : files[n]) + "  " + n)) +
            "\ndirectories=" + (int)ownedDirectories + "\n";
    }

    void Validate()
    {
        CheckDirectory(root);
        CheckDirectory(Target(Docs));
        CheckDirectory(Target(Docs + "vendor"));
        bool skipMenu = !portable && !RegularDirectory(menu);
        bool installed = File.Exists(Target(Marker));
        if (installed) {
            before[Marker] = Hash(Target(Marker));
            string owner = File.ReadAllText(Target(Marker));
            bool hadDesktop = owner.StartsWith(Format + "|desktop\n", StringComparison.Ordinal);
            Check(owner.StartsWith(Format + "|", StringComparison.Ordinal), "Legacy installation");
            var lines = owner.Split('\n');
            int index = 1;
            foreach (string n in Names(hadDesktop)) {
                Check(index < lines.Length, "Incomplete ownership record");
                string line = lines[index++];
                if (Shortcut(n)) {
                    if (line == "-  " + n) continue;
                    Check(line.Length == 66 + n.Length && line.Substring(64) == "  " + n &&
                          line.Take(64).All(ch => Uri.IsHexDigit(ch)), "Invalid shortcut record");
                    // Deleted and personalized shortcuts are not part of the transaction.
                    if (skipMenu && (n == Menu || n == RemoveLink)) continue;
                    if (!File.Exists(Target(n)) || (File.GetAttributes(Target(n)) &
                            (FileAttributes.ReparsePoint | FileAttributes.ReadOnly)) != 0)
                        continue;
                    if (Hash(Target(n)) != line.Substring(0, 64)) continue;
                } else {
                    Check(line == Hash(Target(n)) + "  " + n, "Installation contents changed");
                }
                before.Add(n, line.Substring(0, 64));
            }
            // Earlier v3 records have no directory ownership information. Preserve those directories.
            if (index < lines.Length && lines[index].StartsWith("directories=", StringComparison.Ordinal)) {
                int flags;
                Check(Int32.TryParse(lines[index].Substring("directories=".Length), out flags) &&
                      flags >= 0 && flags <= (portable ? 7 : 15) && lines[index] == "directories=" + flags,
                      "Invalid directory ownership record");
                ownedDirectories = (OwnedDirectory)flags;
                index++;
            }
            Check(index + 1 == lines.Length && lines[index] == "" &&
                  lines[0] == OwnerHeader(hadDesktop), "Invalid ownership record");
            Check(portable == File.Exists(Target("portable.flag")), "Mode mismatch");
        } else {
            // Unrelated documents may remain after uninstall. Check each destination below.
            Check(!remove && !Directory.Exists(Target(Marker)) && !File.Exists(Target("portable.flag")),
                  "Unowned installation");
        }
        if (skipMenu) ownedDirectories &= ~OwnedDirectory.Menu;
        if (remove) return;
        foreach (string n in Names(wantDesktop)) {
            if (skipMenu && (n == Menu || n == RemoveLink)) continue;
            if (!before.ContainsKey(n) && (File.Exists(Target(n)) || Directory.Exists(Target(n)))) {
                if (Shortcut(n)) continue;
                throw new IOException("Destination occupied: " + n);
            }
            after.Add(n, Hash(Path.Combine(stage, n)));
        }
        if (!Directory.Exists(root)) ownedDirectories |= OwnedDirectory.Root;
        if (!Directory.Exists(Target(Docs))) ownedDirectories |= OwnedDirectory.Documents;
        if (!Directory.Exists(Target(Docs + "vendor"))) ownedDirectories |= OwnedDirectory.Vendor;
        if (!portable && !skipMenu && !Directory.Exists(menu)) ownedDirectories |= OwnedDirectory.Menu;
        string record = Path.Combine(stage, Marker);
        using (var file = new FileStream(record, FileMode.CreateNew, FileAccess.Write))
        using (var writer = new StreamWriter(file, new UTF8Encoding(false))) writer.Write(Owner(after, wantDesktop));
        after.Add(Marker, Hash(record));
    }

    void Save()
    {
        foreach (var pair in before) {
            string id = Path.GetFileName(pair.Key);
            string path = Path.Combine(active, id);
            File.Copy(Target(pair.Key), path);
            string hash = Hash(path);
            copies.Add(id, hash);
            backup.Add(pair.Key, path);
            Check(hash == pair.Value, "Changed during backup");
        }
    }

    void WriteFile(string name)
    {
        string target = Target(name);
        string dir = Path.GetDirectoryName(target);
        if (!Directory.Exists(dir)) {
            Directory.CreateDirectory(dir);
            createdDirs.Add(dir);
        }
        string temp = Path.Combine(dir, ".rustxmind-" + Guid.NewGuid().ToString("N") + ".tmp");
        try {
            File.Copy(Path.Combine(stage, name), temp, false);
            Check(Hash(temp) == after[name], "Copy verification failed");
            File.Move(temp, target);
            added.Add(name);
        } finally {
            if (File.Exists(temp)) File.Delete(temp);
        }
    }

    static bool MatchesRegistryValue(string name, object actual, object expected)
    {
        if (Object.Equals(actual, expected)) return true;
        string text = actual as string;
        if (text == null) return false;
        switch (name) {
            case "InstallDir":
            case "InstallLocation":
            case "DisplayIcon":
            case "UninstallString": // Quoted executable only.
                return String.Equals(text, (string)expected, StringComparison.OrdinalIgnoreCase);
            case "QuietUninstallString":
                return text.EndsWith(" /S", StringComparison.Ordinal) &&
                       String.Equals(text, (string)expected, StringComparison.OrdinalIgnoreCase);
            default:
                return false;
        }
    }

    // Capture only the registry values we change, including their original types.
    void SetValues(string path, bool apply)
    {
        var values = RegistryValues(path, root, version);
        using (var existing = Registry.CurrentUser.OpenSubKey(path, apply)) {
            var names = new HashSet<string>(existing == null ? new string[0] : existing.GetValueNames(),
                                            StringComparer.OrdinalIgnoreCase);
            // Bind each key to the original installation, not just a matching directory.
            string prefix = Format + "|" + root + "|";
            string previous = before.ContainsKey(Marker) ? prefix + before[Marker] + "|" : null;
            string owner = names.Contains(RegistryOwner) && existing.GetValueKind(RegistryOwner) == RegistryValueKind.String
                ? existing.GetValue(RegistryOwner) as string : null;
            bool owned = previous != null && owner != null && owner.StartsWith(previous, StringComparison.OrdinalIgnoreCase);
            if (remove && !owned) {
                Check(!names.Contains(RegistryOwner) && !names.Overlaps(values.Keys),
                      "Cannot verify registry ownership. Restore the original registration before removal: " + path);
                return;
            }
            Check(owned || !names.Contains(RegistryOwner), "Conflicting registry owner");
            foreach (string name in values.Keys.ToArray()) {
                if (!names.Contains(name)) {
                    if (remove) values.Remove(name);
                    continue;
                }
                object expected = owned && name == "DisplayVersion" ? owner.Substring(previous.Length) : values[name];
                bool matches = owned &&
                    existing.GetValueKind(name) == (expected is int ? RegistryValueKind.DWord : RegistryValueKind.String) &&
                    MatchesRegistryValue(name, existing.GetValue(name, null, RegistryValueOptions.DoNotExpandEnvironmentNames), expected);
                // Dropping the owner while retaining a conflicting value prevents reinstall.
                Check(matches, "Conflicting registry value: " + name);
            }
            if (!apply) return;
            values.Add(RegistryOwner, remove ? owner : prefix + after[Marker] + "|" + version);
            if (existing == null) undoSettings.Add(() => RemoveEmptyKey(path));
            using (var key = existing ?? Registry.CurrentUser.CreateSubKey(path)) {
                foreach (var item in values) {
                    string name = item.Key;
                    object old = key.GetValue(name, null, RegistryValueOptions.DoNotExpandEnvironmentNames);
                    RegistryValueKind kind = old == null ? RegistryValueKind.None : key.GetValueKind(name);
                    undoSettings.Add(delegate {
                        using (var restore = Registry.CurrentUser.CreateSubKey(path)) {
                            if (old == null) restore.DeleteValue(name, false);
                            else restore.SetValue(name, old, kind);
                        }
                    });
                    if (remove) key.DeleteValue(name, false);
                    else key.SetValue(name, item.Value);
                }
            }
        }
        if (remove) RemoveEmptyKey(path);
    }

    static void RemoveEmptyKey(string path)
    {
        using (var k = Registry.CurrentUser.OpenSubKey(path)) {
            if (k == null || k.SubKeyCount != 0 || k.ValueCount != 0) return;
        }
        Registry.CurrentUser.DeleteSubKey(path, false);
    }

    Dictionary<string, object> RegistryValues(string path, string directory, string release)
    {
        if (path == appKey) return new Dictionary<string, object> {{"InstallDir", directory}};
        string cmd = "\"" + Path.Combine(directory, "Uninstall.exe") + "\"";
        return new Dictionary<string, object> {
            {"DisplayName", "RustXmind"}, {"Publisher", "RustXmind"}, {"DisplayVersion", release},
            {"DisplayIcon", Path.Combine(directory, "rust-xmind.exe")}, {"InstallLocation", directory},
            {"UninstallString", cmd}, {"QuietUninstallString", cmd + " /S"},
            {"NoModify", 1}, {"NoRepair", 1}, {"EstimatedSize", 5900}
        };
    }

    void Register(bool apply)
    {
        if (portable) return;
        SetValues(appKey, apply);
        SetValues(uninstallKey, apply);
    }

    void Apply()
    {
        // Remove the ownership record last. A lock or content change aborts the transaction.
        foreach (string name in before.Keys.OrderBy(n => n == Marker)) {
            Check(Hash(Target(name)) == before[name], "Changed before removal");
            File.Delete(Target(name));
#if TESTING
            if (remove && Fault("removal")) throw new IOException("Interrupted removal");
#endif
        }
        foreach (string name in after.Keys.Where(n => n != Marker)) WriteFile(name);
        Register(true);
#if TESTING
        if (Fault("conflict")) File.WriteAllText(Target("rust-xmind.exe"), "foreign replacement");
        if (Fault("conflict") || Fault("upgrade") || Fault("registration"))
            throw new IOException("Interrupted transaction");
#endif
        if (!remove) {
            foreach (string name in after.Keys.Where(n => n != Marker))
                Check(Hash(Target(name)) == after[name], "Changed before commit");
            WriteFile(Marker);
        }
    }

    bool Rollback()
    {
        bool ok = true;
        undoSettings.Reverse();
        foreach (var undo in undoSettings) {
            try { undo(); } catch { ok = false; }
        }
        foreach (string name in added) {
            try {
                if (!File.Exists(Target(name))) continue;
                string current = Hash(Target(name));
                if (current == after[name]) File.Delete(Target(name));
                else if (!before.ContainsKey(name) || current != before[name]) ok = false;
            } catch { ok = false; }
        }
        foreach (var item in backup.OrderBy(x => x.Key == Marker)) {
            try {
                string target = Target(item.Key);
                Check(Hash(item.Value) == before[item.Key], "Damaged backup");
                if (!File.Exists(target)) File.Copy(item.Value, target, false);
                // Existing paths can belong to another application. Never overwrite a conflict.
                Check(Hash(target) == before[item.Key], "Restore collision");
            } catch { ok = false; }
        }
        createdDirs.Reverse();
        foreach (var dir in createdDirs) TryRemoveEmpty(dir);
        return ok;
    }

    static void TryRemoveEmpty(string dir)
    {
        try { Directory.Delete(dir, false); }
        catch (IOException) { }
        catch (UnauthorizedAccessException) { }
    }

    // Only a successful commit or a verified rollback can enter the cleanup state.
    // The receipt contains no user-controlled paths. An interrupted active transaction
    // is always kept for recovery, even when its backup files look valid.
    void PrepareReceipt()
    {
        string receipt = Path.Combine(active, Receipt);
        using (var stream = new FileStream(receipt + ".pending", FileMode.CreateNew, FileAccess.Write))
        using (var writer = new StreamWriter(stream)) {
            writer.WriteLine(Format);
            foreach (var id in copies.Keys.OrderBy(x => x)) writer.WriteLine(copies[id] + "  " + id);
        }
    }

    // Only for verified backup copies and their completed receipt.
    // Never clear attributes on live files or on unresolved rollback data.
    static void DeleteBackup(string path)
    {
        var attributes = File.GetAttributes(path);
        Check((attributes & FileAttributes.ReparsePoint) == 0, "Linked backup");
        if ((attributes & FileAttributes.ReadOnly) != 0)
            File.SetAttributes(path, attributes & ~FileAttributes.ReadOnly);
        File.Delete(path);
    }

    void Cleanup()
    {
        string folder = finished;
        if (Directory.Exists(active)) {
            CheckDirectory(active);
            Check(File.Exists(Path.Combine(active, Receipt)), "Unresolved rollback");
            if (Directory.Exists(finished)) {
                // Never claim an existing empty directory. Retry completed backups in place.
                CheckDirectory(finished);
                Check(Directory.GetFileSystemEntries(finished).Length == 0, "Occupied cleanup directory");
                folder = active;
            } else {
                Directory.Move(active, finished);
            }
        }
        if (!Directory.Exists(folder)) return;
        CheckDirectory(folder);
        string receipt = Path.Combine(folder, Receipt);
        if (!File.Exists(receipt)) {
            Check(Directory.GetFileSystemEntries(folder).Length == 0, "Unknown cleanup contents");
            return;
        }
        Check((File.GetAttributes(receipt) & FileAttributes.ReparsePoint) == 0, "Linked cleanup receipt");
        string[] lines = File.ReadAllLines(receipt);
        Check(lines.Length >= 1 && lines.Length <= 13 && lines[0] == Format, "Unknown cleanup state");
        var pending = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        for (int i = 1; i < lines.Length; ++i) {
            Check(lines[i].Length > 66, "Invalid cleanup entry");
            string name = lines[i].Substring(66);
            Check(Payload.Select(p => Path.GetFileName(p)).Concat(new[] {
                Desktop, Menu, RemoveLink, "portable.flag", ".owner"
            }).Contains(name), "Unknown backup name");
            string path = Path.Combine(folder, name);
            if (!File.Exists(path)) continue;
            Check(Hash(path) == lines[i].Substring(0, 64), "Changed backup retained");
            Check(pending.Add(path), "Duplicate backup entry");
        }
        Check(Directory.GetFileSystemEntries(folder).Length == pending.Count + 1, "Unknown files retained");
#if TESTING
        if (Fault("cleanup") && pending.Count > 0) {
            using (File.OpenRead(pending.Last()))
                foreach (string path in pending) DeleteBackup(path);
        }
#endif
        foreach (string path in pending) DeleteBackup(path);
        DeleteBackup(receipt);
        Directory.Delete(folder, false);
    }

#if TESTING
    bool Fault(string name) { return File.Exists(Path.Combine(root, "fail-" + name)); }
#endif

    int Run(bool cleanupOnly)
    {
        CheckDirectory(root);
        // A file at either reserved path would block the post-commit rename.
        CheckDirectory(active);
        CheckDirectory(finished);
        if (Directory.Exists(active) && !File.Exists(Path.Combine(active, Receipt))) return 3;
        try { Cleanup(); } catch { return 5; }
        if (cleanupOnly) return 0;
        Validate();
        Register(false);
        Directory.CreateDirectory(root);
        Check(CreateDirectory(active, IntPtr.Zero), "Transaction already in progress");
        bool committed = false, prepared = false;
        try {
            Save();
            PrepareReceipt();
            prepared = true;
            Apply();
            committed = true;
        } catch (Exception e) {
            Console.Error.WriteLine(e.Message);
            if (!Rollback()) return 3;
        }
        if (remove && committed) {
            if (ownedDirectories.HasFlag(OwnedDirectory.Vendor)) TryRemoveEmpty(Target(Docs + "vendor"));
            if (ownedDirectories.HasFlag(OwnedDirectory.Documents)) TryRemoveEmpty(Target(Docs));
            if (!portable && ownedDirectories.HasFlag(OwnedDirectory.Menu) && RegularDirectory(menu)) TryRemoveEmpty(menu);
        }
        try {
            string receipt = Path.Combine(active, Receipt);
            if (!prepared) {
                File.Delete(receipt + ".pending");
                PrepareReceipt();
            }
            File.Move(receipt + ".pending", receipt);
#if TESTING
            if (Fault("rename")) {
                using (File.OpenRead(Path.Combine(active, "rust-xmind.exe"))) Cleanup();
            }
#endif
            Cleanup();
        } catch (Exception e) {
            Console.Error.WriteLine(e.Message);
            if (Directory.Exists(active) && !File.Exists(Path.Combine(active, Receipt))) return 3;
            return committed ? 4 : 5;
        }
        if (remove && committed && ownedDirectories.HasFlag(OwnedDirectory.Root)) TryRemoveEmpty(root);
        return committed ? 0 : 2;
    }

    public static int Main(string[] args)
    {
        try {
            Check(args.Length == 5 && new[] {"install", "remove", "cleanup"}.Contains(args[0]),
                  "Invalid arguments");
            return new InstallTransaction(args).Run(args[0] == "cleanup");
        } catch (Exception e) {
            Console.Error.WriteLine(e.Message);
            return 2;
        }
    }
}
