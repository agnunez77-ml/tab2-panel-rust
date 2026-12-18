#!/system/bin/sh
# Graba una imagen SOLO en la particion RECOVERY (mmcblk0p6) y la relee.
# Uso (root): sh grabar_recovery.sh <imagen> <sha256 esperado>
I=$1; S=$2; P=/dev/block/mmcblk0p6
N=/dev/block/platform/omap/omap_hsmmc.1/by-name/RECOVERY
die(){ echo "ABORTA: $1"; exit 1; }
h(){ sha256sum "$1" | busybox cut -d' ' -f1; }
[ "$(busybox readlink -f $N)" = "$P" ] || die "RECOVERY no apunta a $P"
[ "$(cat /sys/block/mmcblk0/mmcblk0p6/size)" = 16384 ] || die "tamano de particion inesperado"
[ -f "$I" ] || die "no existe la imagen"
L=$(busybox wc -c < "$I" | busybox tr -d " ")
[ "$L" -gt 0 ] && [ "$L" -le 8388608 ] && [ $((L % 2048)) = 0 ] || die "tamano de imagen invalido: $L"
[ "$(busybox head -c 8 "$I")" = "ANDROID!" ] || die "no es imagen de arranque"
[ "$(h "$I")" = "$S" ] || die "el hash de la imagen no coincide"
echo "controles OK, grabando $L bytes en $P"
busybox dd if="$I" of=$P bs=2048 conv=fsync || die "fallo dd"
sync
echo 3 > /proc/sys/vm/drop_caches
R=$(busybox dd if=$P bs=2048 count=$((L / 2048)) 2>/dev/null | sha256sum | busybox cut -d' ' -f1)
echo "releido $R"
[ "$R" = "$S" ] && echo "RESULTADO: OK" || echo "RESULTADO: NO COINCIDE"
