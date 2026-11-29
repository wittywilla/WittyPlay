// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

package lowlabel

import (
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"golang.org/x/sys/windows"
)

// labelled says whether dir carries the low-integrity label.
func labelled(t *testing.T, dir string) bool {
	t.Helper()
	sd, err := windows.GetNamedSecurityInfo(dir, windows.SE_FILE_OBJECT, windows.LABEL_SECURITY_INFORMATION)
	if err != nil {
		t.Fatal(err)
	}
	return strings.Contains(sd.String(), "(ML;OICI;NW;;;LW)")
}

// A folder in the account's own profile takes the label as it is.
func TestFolderLabelsAFolderOfTheAccountsOwn(t *testing.T) {
	dir := t.TempDir()
	if err := Folder(dir); err != nil {
		t.Fatal(err)
	}
	if !labelled(t, dir) {
		t.Fatal("no low-integrity label on the folder")
	}
}

// A folder where the account may change files but not the label, as on a data drive (Modify
// from "Authenticated Users" and nothing of its own), is still labelled: the runner there used
// to be left at normal integrity, with "Access is denied" in the log.
func TestFolderLabelsWhereTheAccountOnlyHasModify(t *testing.T) {
	dir := filepath.Join(t.TempDir(), "saves")
	if err := os.Mkdir(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	// What a folder on another drive has: nothing inherited from the profile, Modify for everyone signed in.
	if out, err := exec.Command("icacls", dir, "/inheritance:r", "/grant:r", "*S-1-5-11:(OI)(CI)M").CombinedOutput(); err != nil {
		t.Skipf("icacls couldn't set the folder up: %v: %s", err, out)
	}
	sd, _ := windows.SecurityDescriptorFromString(label)
	sacl, _, _ := sd.SACL()
	if err := windows.SetNamedSecurityInfo(dir, windows.SE_FILE_OBJECT, windows.LABEL_SECURITY_INFORMATION, nil, nil, nil, sacl); err == nil {
		t.Skip("this account may label the folder anyway (an administrator's token), so there is nothing to show")
	}
	if err := Folder(dir); err != nil {
		t.Fatalf("the folder wasn't labelled: %v", err)
	}
	if !labelled(t, dir) {
		t.Fatal("no low-integrity label on the folder")
	}
}
