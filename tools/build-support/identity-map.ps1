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
        hub_class = 'OrielFolderDev.Hub.v1';
        exit_for_update = 'OrielFolderDev.ExitForUpdate.v1';
        archive_staging_prefix = 'OrielFolderDevArchive_';
        archive_open_dir = 'OrielFolderDev_Archive';
        archive_preview_dir = 'OrielFolderDevArchive_preview';
        data_dir_name = 'OrielFolderDev'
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
        data_dir_name = 'OrielFolder'
    }
}
