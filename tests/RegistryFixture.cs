// File-backed HKCU substitute for restricted test environments only.
#if TESTING && FILE_REGISTRY
using System;
using System.IO;
using Microsoft.Win32;

internal sealed class TestRegistry : IDisposable
{
    public static TestRegistry CurrentUser = new TestRegistry(Environment.GetEnvironmentVariable("RX_TEST_HKCU"));
    readonly string root;
    TestRegistry(string dir) { root = dir; }
    public TestRegistry OpenSubKey(string path, bool write = false)
    {
        string dir = Path.Combine(root, path);
        return Directory.Exists(dir) ? new TestRegistry(dir) : null;
    }
    public TestRegistry CreateSubKey(string path)
    {
        return new TestRegistry(Directory.CreateDirectory(Path.Combine(root, path)).FullName);
    }
    public string[] GetValueNames() { return Array.ConvertAll(Directory.GetFiles(root), Path.GetFileName); }
    public int ValueCount { get { return Directory.GetFiles(root).Length; } }
    public int SubKeyCount { get { return Directory.GetDirectories(root).Length; } }
    public void DeleteSubKey(string path, bool fail) { Directory.Delete(Path.Combine(root, path)); }
    public void DeleteValue(string name, bool fail) { File.Delete(Path.Combine(root, name)); }
    public void SetValue(string name, object value, RegistryValueKind kind = RegistryValueKind.Unknown)
    {
        if (kind == RegistryValueKind.Unknown)
            kind = value is int ? RegistryValueKind.DWord : RegistryValueKind.String;
        File.WriteAllText(Path.Combine(root, name), ((int)kind).ToString() + ":" + value);
    }
    public RegistryValueKind GetValueKind(string name)
    {
        return (RegistryValueKind)int.Parse(File.ReadAllText(Path.Combine(root, name)).Split(':')[0]);
    }
    public object GetValue(string name, object fallback = null, RegistryValueOptions options = RegistryValueOptions.None)
    {
        string path = Path.Combine(root, name);
        if (!File.Exists(path)) return fallback;
        string text = File.ReadAllText(path);
        string value = text.Substring(text.IndexOf(':') + 1);
        return GetValueKind(name) == RegistryValueKind.DWord ? (object)int.Parse(value) : value;
    }
    public void Dispose() {}
}
#endif
