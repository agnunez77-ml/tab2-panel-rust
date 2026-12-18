# Copia el firmware del WiFi desde la tablet (Android, por adb). Solo lee.
adb pull /system/etc/wifi/bcmdhd_sta.bin "$PSScriptRoot\fw_sta.bin"
adb pull /system/etc/wifi/nvram_net.txt "$PSScriptRoot\nvram.txt"
Get-Item "$PSScriptRoot\fw_sta.bin", "$PSScriptRoot\nvram.txt" | Format-Table Name, Length
