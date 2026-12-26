"""Offline regression checks for the SSH transport verification harness."""
from pathlib import Path
import subprocess
import sys
import unittest


class SshPtyHarnessTests(unittest.TestCase):
    def test_isolated_transport_preserves_target_guard_and_client_path(self):
        script = Path(__file__).resolve().parents[1] / "verify-ssh-pty.py"
        subprocess.run([sys.executable, str(script), "--self-test"], check=True, timeout=30)


if __name__ == "__main__":
    unittest.main()
