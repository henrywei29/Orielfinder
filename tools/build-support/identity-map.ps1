function Assert-KeyHelperPair([string]$Main, [string]$Helper, [string]$Expected) {
    if ($Expected -cnotmatch '^[0-9A-F]{64}$' -or
        (Get-FileHash -LiteralPath $Helper -Algorithm SHA256).Hash -cne $Expected -or
        -not [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($Main)).Contains($Expected)) {
        throw 'Keyboard helper does not match the digest embedded in the application.'
    }
}

$identityMap = @{
    keyHelper = @{ Label = 'keyboard helper'; Cargo = 'OrielFolderDev-KeyHelper.exe'; Dev = 'OrielFolderDev.KeyHelper.exe'; Release = 'OrielFolder.KeyHelper.exe' }
    proxy32 = @{ Label = '32-bit file dialog adapter'; Cargo = 'i686-pc-windows-msvc/release/oriel_filedlg_proxy.dll'; Dev = 'OrielFolderDev.FileDialogProxy32.dll'; Release = 'OrielFolder.FileDialogProxy32.dll' }
    proxy = @{ Label = 'file dialog adapter'; Cargo = 'oriel_filedlg_proxy.dll'; Dev = 'OrielFolderDev.FileDialogProxy.dll'; Release = 'OrielFolder.FileDialogProxy.dll' }
    bins = @(
        @{ Label = 'exe'; Cargo = 'OrielFolderDev.exe'; Dev = 'OrielFolderDev.exe'; Release = 'OrielFolder.exe' }
        @{ Label = 'thumbnail worker'; Cargo = 'OrielFolderDev-Thumbs.exe'; Dev = 'OrielFolderDev.Thumbs.exe'; Release = 'OrielFolder.Thumbs.exe' }
        @{ Label = 'PDF worker'; Cargo = 'OrielFolderDev-PdfHost.exe'; Dev = 'OrielFolderDev.PdfHost.exe'; Release = 'OrielFolder.PdfHost.exe' }
        @{ Label = 'Office worker'; Cargo = 'OrielFolderDev-OfficeHost.exe'; Dev = 'OrielFolderDev.OfficeHost.exe'; Release = 'OrielFolder.OfficeHost.exe' }
        @{ Label = 'browser host'; Cargo = 'OrielFolderDev-BrowserHost.exe'; Dev = 'OrielFolderDev.BrowserHost.exe'; Release = 'OrielFolder.BrowserHost.exe' }
    )
    Dev = @{
        display_name = 'OrielFolder Dev';
        app_user_model_id = 'OrielFolder.Dev';
        run_value_name = 'OrielFolderDev';
        mutex_name = 'Local\OrielFolderDev.SingleInstance.v1';
        hub_class = 'OrielFolderDev.Hub.v1';
        exit_for_update = 'OrielFolderDev.ExitForUpdate.v1';
        archive_staging_prefix = 'OrielFolderDevArchive_';
        archive_open_dir = 'OrielFolderDev_Archive';
        archive_preview_dir = 'OrielFolderDevArchive_preview';
        data_dir_name = 'OrielFolderDev';
        product_id = '0CB0E605-C65B-4C45-B4CC-30759391575C'
    }
    Release = @{
        display_name = 'OrielFolder';
        app_user_model_id = 'OrielFolder';
        run_value_name = 'OrielFolder';
        mutex_name = 'Local\OrielFolder.SingleInstance.v1';
        hub_class = 'OrielFolder.Hub.v1';
        exit_for_update = 'OrielFolder.ExitForUpdate.v1';
        archive_staging_prefix = 'OrielFolderArchive_';
        archive_open_dir = 'OrielFolder_Archive';
        archive_preview_dir = 'OrielFolderArchive_preview';
        data_dir_name = 'OrielFolder';
        product_id = 'C0DC1E62-1BE8-43CD-AE5D-4ACAC85F009F'
    }
}
