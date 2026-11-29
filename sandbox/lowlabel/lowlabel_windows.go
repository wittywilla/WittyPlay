// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

package lowlabel

import (
	"errors"

	"golang.org/x/sys/windows"
)

// label marks a folder, and what's made in it, writable at low integrity.
const label = "S:(ML;OICI;NW;;;LW)"

// Folder labels dir, and what's made in it, writable at low integrity.
//
// Windows only lets an account change a label where it holds WRITE_OWNER. An account has that in
// its own profile, but a data folder on another drive usually gives it Modify and no more, and
// the label is refused there ("Access is denied"). The folder's owner may always change who is
// allowed what, so when the label is refused this account is given full control of the folder
// first, and the label is tried once more.
func Folder(dir string) error {
	sd, err := windows.SecurityDescriptorFromString(label)
	if err != nil {
		return err
	}
	sacl, _, err := sd.SACL()
	if err != nil {
		return err
	}
	set := func() error {
		return windows.SetNamedSecurityInfo(dir, windows.SE_FILE_OBJECT, windows.LABEL_SECURITY_INFORMATION, nil, nil, nil, sacl)
	}
	err = set()
	if !errors.Is(err, windows.ERROR_ACCESS_DENIED) {
		return err
	}
	if grantSelf(dir) != nil {
		return err // what the label said: the reason it can't be done
	}
	return set()
}

// grantSelf gives this process's account full control of dir and what's made in it, keeping
// everything else the folder allows. It works for the folder's owner, which is who made it.
func grantSelf(dir string) error {
	user, err := windows.GetCurrentProcessToken().GetTokenUser()
	if err != nil {
		return err
	}
	old, err := windows.GetNamedSecurityInfo(dir, windows.SE_FILE_OBJECT, windows.DACL_SECURITY_INFORMATION)
	if err != nil {
		return err
	}
	dacl, _, err := old.DACL()
	if err != nil {
		return err
	}
	acl, err := windows.ACLFromEntries([]windows.EXPLICIT_ACCESS{{
		AccessPermissions: windows.GENERIC_ALL,
		AccessMode:        windows.GRANT_ACCESS,
		Inheritance:       windows.SUB_CONTAINERS_AND_OBJECTS_INHERIT,
		Trustee: windows.TRUSTEE{
			TrusteeForm:  windows.TRUSTEE_IS_SID,
			TrusteeType:  windows.TRUSTEE_IS_USER,
			TrusteeValue: windows.TrusteeValueFromSID(user.User.Sid),
		},
	}}, dacl)
	if err != nil {
		return err
	}
	return windows.SetNamedSecurityInfo(dir, windows.SE_FILE_OBJECT, windows.DACL_SECURITY_INFORMATION, nil, nil, acl, nil)
}
