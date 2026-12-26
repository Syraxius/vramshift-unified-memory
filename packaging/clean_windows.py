"""Exercise unattended Setup.exe installation and removal on an empty GitHub-hosted Windows runner."""
import ctypes as c
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys


def registration():
    import winreg
    path = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\VRAMShift"
    try:
        key = winreg.OpenKey(winreg.HKEY_CURRENT_USER, path)
    except FileNotFoundError:
        return None
    with key:
        return {name: winreg.QueryValueEx(key, name)[0] for name in (
            "DisplayName", "DisplayVersion", "InstallLocation", "UninstallString", "QuietUninstallString")}


def exercise(kit):
    if (os.name != "nt" or os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted"
            or os.environ.get("GITHUB_ACTIONS") != "true"):
        raise RuntimeError("Use a disposable GitHub-hosted Windows runner")
    home = Path(os.environ["LOCALAPPDATA"]) / "VRAMShift"
    programs = c.create_unicode_buffer(260)
    if c.windll.shell32.SHGetFolderPathW(None, 2, None, 0, programs):
        raise RuntimeError("Could not locate Start menu")
    link = Path(programs.value) / "VRAMShift Unified Memory Preview.lnk"
    catalog = home / "apps.v1.json"
    target = home / "versions" / hashlib.sha256((kit / "manifest.json").read_bytes()).hexdigest()[:16]
    helper = home / "setup" / "Uninstall.exe"
    if registration() or any(p.exists() for p in (home.parent / "NVSwitchboard", target.parent, catalog,
                                                  home / "apps.xml", link, helper)):
        raise RuntimeError("Expected a fresh Windows profile")

    def cli(*args, data=None):
        return json.loads(subprocess.check_output([target / "vramshiftctl.exe", *args],
                          input=json.dumps(data).encode() if data else None, timeout=45))["result"]

    subprocess.run([kit / "Setup.exe", "--install"], check=True, timeout=60)
    try:
        expected = dict(DisplayName="VRAMShift Unified Memory",
                        DisplayVersion=json.loads((kit / "manifest.json").read_bytes())["version"],
                        InstallLocation=str(target), UninstallString=f'"{helper}" --uninstall',
                        QuietUninstallString=f'"{helper}" --uninstall-quiet')
        if registration() != expected or helper.read_bytes() != (kit / "Setup.exe").read_bytes():
            raise RuntimeError("Missing or incorrect Installed apps registration")
        if not link.is_file() or not cli("check")["passed"]:
            raise RuntimeError("Missing shortcut or invalid installation")
        state = cli("status")
        if state["rows"]:
            raise RuntimeError("Unexpected default applications")
        cli("add", "-", "--revision", state["revision"], data=dict(Name="Test app",
            File=sys.executable, Folder=str(kit), Standalone="true"))
        original = catalog.read_bytes()
        subprocess.run([target / "VRAMShift.exe", "--check-controller"], check=True, timeout=30)
        # Exercise the installed copy independently of the downloaded installer.
        subprocess.run([helper, "--uninstall-quiet"], check=True, timeout=60)
        if registration() or link.exists() or target.exists() or helper.exists() or catalog.read_bytes() != original:
            raise RuntimeError("Installed apps removal failed or changed the catalog")
        subprocess.run([kit / "Setup.exe", "--install"], check=True, timeout=60)
        if registration() != expected:
            raise RuntimeError("Reinstall did not restore Installed apps")
    finally:
        subprocess.run([kit / "Setup.exe", "--remove"], check=True, timeout=60)
    if registration() or link.exists() or target.exists() or helper.exists() or catalog.read_bytes() != original:
        raise RuntimeError("Removal failed or did not preserve the catalog")
    print("PASS clean Windows account, Installed apps, shortcut, CLI, desktop, removal and reinstall")


if __name__ == "__main__":
    exercise(Path(sys.argv[1]).resolve())
