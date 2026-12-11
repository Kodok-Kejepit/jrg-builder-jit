/* `{:.N}` atas `f128` (jrg_desimal_f128_p) lawan quadmath_snprintf("%.*Qf"): eksponen acak, dekat 1, pola titik
 * tengah, N kecil/sedang dan sesekali sampai 16 600. Mutasi setengah-ke-atas: 777 beda per 300 ribu kasus. */
#include <quadmath.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>
typedef unsigned __int128 u128;
unsigned long long jrg_desimal_f128_p(const u128 *bit, int nd, char *p);
static unsigned long long s = 88172645463325252ULL;
static unsigned long long acak(void) { s ^= s << 13; s ^= s >> 7; s ^= s << 17; return s; }
static char a[40000], b[40000];
int main(int argc, char **argv) {
    long N = atol(argv[1]); long beda = 0;
    for (long i = 0; i < N; i++) {
        u128 bit = ((u128)acak() << 64) | acak();
        int pilih = acak() % 4;
        if (pilih == 0) { /* eksponen dekat 1 */ bit = (bit & ~((u128)0x7fff << 112)) | ((u128)(16383 - 40 + acak() % 120) << 112); }
        if (pilih == 1) { /* bilangan pecahan kecil berpola setengah */ bit &= ~(((u128)1 << 100) - 1); bit = (bit & ~((u128)0x7fff << 112)) | ((u128)(16383 - 5 + acak() % 15) << 112); }
        int be = (int)((bit >> 112) & 0x7fff); if (be == 0x7fff) continue;
        int nd = acak() % 4 == 0 ? (int)(acak() % 200) : (int)(acak() % 40);
        if (i % 5000 == 0) nd = (int)(acak() % 16600);
        __float128 x; memcpy(&x, &bit, 16);
        int nb = quadmath_snprintf(b, sizeof b, "%.*Qf", nd, x);
        if (nd > 16500) continue;
        unsigned long long na = jrg_desimal_f128_p(&bit, nd, a);
        if ((int)na != nb || memcmp(a, b, na)) { if (beda < 5) printf("BEDA nd=%d\n C=%.*s\n Q=%s\n", nd, (int)na < 200 ? (int)na : 200, a, nb < 200 ? b : "(panjang)"); beda++; }
    }
    printf("kasus %ld, beda %ld\n", N, beda);
    return beda != 0;
}
