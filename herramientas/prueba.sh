#!/system/bin/sh
# Prueba los drivers del kernel propio sobre Android y SIEMPRE reinicia al final.
# Uso (root): sh prueba.sh <segundos sin uso>
D=/data/local/tmp
trap '' HUP
echo tab2rust > /sys/power/wake_lock
( sleep 300; reboot ) &
stop
sleep 3
echo 3-0048 > /sys/bus/i2c/drivers/melfas_ts/unbind
echo "driver suelto: $?"
sleep 1
echo 120 > /sys/class/backlight/panel/brightness
$D/prueba_tactil ${1:-60}
echo "salida: $?"
chmod 644 $D/pizarra.raw
dmesg | grep -i -E 'melfas|tsp|Oops|BUG|Unhandled' | tail -n 12
echo "REINICIA"
sync
sleep 4
reboot
