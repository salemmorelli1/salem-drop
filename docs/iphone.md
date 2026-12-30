# iPhone Files and Windows

**Scope.** Test the folder workflow on a trusted home network with your iPhone and Windows PC. Use a copy of a small picture or a disposable PDF first. Keep the original on the phone. This guide uses the built-in Files app, not the AirDrop menu.

## 1. Prepare a dedicated folder

In Git Bash, work from the directory containing the built Windows executable.

```bash
./salem-drop.exe self-test
./salem-drop.exe paths
./salem-drop.exe files "$HOME/SalemDrop-Exchange" init
```

The last command creates **To PC** and **From PC**. It does not enable sharing. Use a new, dedicated local directory under your own account. Keep the private data folder, tickets, Downloads and the rest of your profile outside the share.

## 2. Connect Files

Use an existing password-protected, encrypted Windows SMB share dedicated to this exchange, or have the computer owner configure one. Both devices must be able to reach each other on the trusted private network. Some guest networks isolate clients.

- Share only the exchange directory. Limit both share and filesystem access to the intended account. Prefer a dedicated, non-administrator account. Use authenticated, encrypted SMB 3. Keep guest access off.
- The optional example below creates a temporary share on a personal PC. It requires an elevated Windows PowerShell window under the **same user** that created the folder. Inspect the path and account before running. If you cannot use this account or require a different folder, use your own restricted share instead.
- The example leaves network profiles, firewall rules, account credentials and NTFS permissions unchanged. Use it only if file sharing is already permitted on your private network. Do not expose SMB to the internet or forward any ports.

```powershell
$folder = Join-Path $env:USERPROFILE 'SalemDrop-Exchange'
$account = [Security.Principal.WindowsIdentity]::GetCurrent().Name
Get-NetConnectionProfile | Select-Object Name, NetworkCategory
Get-ChildItem -LiteralPath $folder -Force
$account
```

Proceed only if the directory contains just your exchange folders, the account is correct and all active networks are trusted and private. In the same PowerShell window, the following creates a new temporary share. Skip it if you already have one.

```powershell
if ((Get-NetConnectionProfile | Where-Object NetworkCategory -ne 'Private')) {
    throw 'Use a trusted private network.'
}
if (Get-SmbShare -Name SalemDrop -ErrorAction SilentlyContinue) {
    throw 'A share with this name already exists.'
}
if (-not (Get-SmbServerConfiguration).RejectUnencryptedAccess) {
    throw 'This server permits unencrypted clients. Stop and review its policy.'
}
New-SmbShare -Name SalemDrop -Path $folder -ChangeAccess $account -Temporary -EncryptData $true -CachingMode None -ErrorAction Stop
Get-SmbShareAccess -Name SalemDrop
Get-NetIPConfiguration | Select-Object InterfaceAlias, IPv4Address
```

On the iPhone choose **Files → Browse → … → Connect to Server**. Enter `smb://YOUR-PC-IP/SalemDrop`, replacing the placeholder with the PC's private IPv4 address. Choose **Registered User**. Enter the permitted Windows account name and its password directly on your phone. A Windows Hello PIN is different from that password. Never send credentials in chat or put them in a script.

If the connection fails, check the PC address, share name, password, Windows network profile and router isolation. An incompatible SMB client or local policy may prevent this test. Keep encryption, password protection and the firewall enabled. The Rust TLS server does not need to run for Files.

## 3. iPhone to PC

In Photos, select a test photo and use **Share → Save to Files**. Choose **SalemDrop → To PC**. Wait until the iPhone has finished copying. Check the actual name because iOS may change formats on export.

```bash
./salem-drop.exe files "$HOME/SalemDrop-Exchange" list
./salem-drop.exe files "$HOME/SalemDrop-Exchange" import "IMG_0001.HEIC"
./salem-drop.exe pending
./salem-drop.exe accept TRANSFER_ID
./salem-drop.exe paths
```

Substitute the listed filename and its actual ID. To decline, use `reject TRANSFER_ID` instead. Approval moves the verified content into your private **Received** directory. Import, accept and reject leave the original shared copy in **To PC**. Repeating an import creates another pending item. Clean up the exchange manually once you have verified the transfer.

## 4. PC to iPhone

```bash
./salem-drop.exe files "$HOME/SalemDrop-Exchange" publish "$HOME/Downloads/example.pdf"
```

Use a real document path. In Files, open **From PC** and copy the document to **On My iPhone**. Open that local copy after disconnecting to verify it was saved. The shared copy remains accessible to the permitted account until you remove it or stop sharing.

## 5. End the session

Wait for all transfers to finish, close any open files and eject the server in Files. For the temporary share you created in step 2, use the same PowerShell window. Verify the path before confirming removal.

```powershell
$share = Get-SmbShare -Name SalemDrop -ErrorAction Stop
if ($share.Path -eq $folder -and $share.Temporary) {
    Remove-SmbShare -Name SalemDrop -Confirm
}
```

Only remove the share you created. Removing a share disconnects clients. It leaves the files on disk. Existing shares managed by someone else should remain unchanged.

## Device checklist

| Test | Expected result |
| --- | --- |
| Photograph in each direction | Verify the exported image opens and check its format |
| PDF in each direction | Check page count, bytes and filename |
| Large video | Start with free space for three copies, then verify playback and byte count |
| Second copy with the same name | Both copies remain with distinct filenames |
| Decline and disconnect | No private accepted file appears, and the source remains |
| Networking | Ordinary Wi-Fi stays available. Record any interruption and stop testing if it occurs. |

For byte-level verification, copy a known PC file to iPhone storage and back through Files without converting it, then compare both files with `sha256sum`. A Photos export may be a different representation of the original. No physical device results are claimed by the automated suite.

[Apple Files guide](https://support.apple.com/guide/iphone/iphe9aff429a/26/ios/26) · [Windows SMB encryption](https://learn.microsoft.com/windows-server/storage/file-server/smb-security) · [Create a share](https://learn.microsoft.com/powershell/module/smbshare/new-smbshare) · [Remove a share](https://learn.microsoft.com/powershell/module/smbshare/remove-smbshare)
