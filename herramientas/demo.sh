#!/system/bin/sh
# Frena la interfaz de Android, corre la demo y la vuelve a levantar siempre.
# Uso (root): sh demo.sh <segundos>
D=/data/local/tmp
B=/sys/class/backlight/panel/brightness
OLD=$(cat $B)
trap 'echo $OLD > $B; start' EXIT
trap 'exit 1' HUP INT TERM
stop
sleep 3
echo 120 > $B
$D/pantalla dibujar ${1:-90}
chmod 644 $D/pantalla.bmp
echo "interfaz: levantando"
