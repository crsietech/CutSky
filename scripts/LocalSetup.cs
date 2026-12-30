 // SPDX-License-Identifier: AGPL-3.0-or-later
using System;
using System.IO;
using System.Reflection;
using System.Windows.Forms;
[assembly: AssemblyTitle("CutSky Setup")]
[assembly: AssemblyCompany("Ramesh")]
[assembly: AssemblyProduct("CutSky")]
class LocalSetup {
    [STAThread]
    static int Main(string[] args) {
        bool test = args.Length == 2 && args[0] == "--extract";
        try {
            string root = test ? Path.GetFullPath(args[1]) : Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                "Programs", "CutSky", Guid.NewGuid().ToString("N"));
            if (Directory.Exists(root)) throw new IOException("Destination already exists.");
            if (!test && MessageBox.Show("Install CutSky alongside your existing editor? This test build is unsigned.\n\nDeveloped by Ramesh · crsie.com\ncrsietech@gmail.com\nBased on Concat by Jareer Abdullah.", "CutSky", MessageBoxButtons.OKCancel) != DialogResult.OK) return 2;
            Directory.CreateDirectory(root);
            var assembly = Assembly.GetExecutingAssembly();
            foreach (string name in assembly.GetManifestResourceNames()) {
                if (Path.GetFileName(name) != name) throw new IOException("Invalid filename");
                using (var input = assembly.GetManifestResourceStream(name))
                using (var output = new FileStream(Path.Combine(root, name), FileMode.CreateNew))
                    input.CopyTo(output);
            }
            if (!test) {
                dynamic shell = Activator.CreateInstance(Type.GetTypeFromProgID("WScript.Shell"));
                dynamic link = shell.CreateShortcut(Path.Combine(
                    Environment.GetFolderPath(Environment.SpecialFolder.Programs), "CutSky.lnk"));
                link.TargetPath = Path.Combine(root, "CutSky.exe");
                link.WorkingDirectory = root;
                link.Save();
                MessageBox.Show("Search Start for CutSky. Installed in " + root);
            }
            return 0;
        } catch (Exception error) {
            if (!test) MessageBox.Show(error.Message, "Installation failed");
            else Console.Error.WriteLine(error);
            return 1;
        }
    }
}
