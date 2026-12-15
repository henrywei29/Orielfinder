$identityMap = @{
    bins = @(
        @{ Label = 'exe'; Cargo = 'OrielFolderDev.exe'; Dev = 'OrielFolderDev.exe'; Release = 'OrielFolder.exe' }
        @{ Label = 'thumbnail worker'; Cargo = 'OrielFolderDev-Thumbs.exe'; Dev = 'OrielFolderDev.Thumbs.exe'; Release = 'OrielFolder.Thumbs.exe' }
        @{ Label = 'PDF worker'; Cargo = 'OrielFolderDev-PdfHost.exe'; Dev = 'OrielFolderDev.PdfHost.exe'; Release = 'OrielFolder.PdfHost.exe' }
        @{ Label = 'Office worker'; Cargo = 'OrielFolderDev-OfficeHost.exe'; Dev = 'OrielFolderDev.OfficeHost.exe'; Release = 'OrielFolder.OfficeHost.exe' }
    )
    Dev = @{
        display_name = 'OrielFolder Dev';
        app_user_model_id = 'OrielFolder.Dev';
        run_value_name = 'OrielFolderDev';
        mutex_name = 'Local\OrielFolderDev.SingleInstance.v1';
        data_dir_name = 'OrielFolderDev'
    }
    Release = @{
        display_name = 'OrielFolder';
        app_user_model_id = 'OrielFolder';
        run_value_name = 'OrielFolder';
        mutex_name = 'Local\OrielFolder.SingleInstance.v1';
        data_dir_name = 'OrielFolder'
    }
}
