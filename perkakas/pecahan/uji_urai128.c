/* Uji urai `f128` (`jrg_urai_f128`, src/llvm/pecahan.c) lawan `strtoflt128` libquadmath, bit demi bit.
 * Teks: `%.40Qe` dari bit acak, titik tengah tepat dua tetangga (± sedikit), digit acak; dijalankan uji_urai128.sh. */
#include <quadmath.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef unsigned __int128 u128;
int jrg_urai_f128(const char *s, unsigned long long n, u128 *hasil);

static unsigned long long st = 0x9e3779b97f4a7c15ULL;
static unsigned long long acak(void) { st ^= st << 13; st ^= st >> 7; st ^= st << 17; return st; }
static u128 acak128(void) { return ((u128)acak() << 64) | acak(); }
static u128 bit_dari(__float128 q) { u128 b; memcpy(&b, &q, 16); return b; }
static __float128 dari_bit(u128 b) { __float128 q; memcpy(&q, &b, 16); return q; }
static int adalah_nan(u128 b) { return ((b >> 112) & 0x7fff) == 0x7fff && (b << 16) != 0; }

static long beda = 0, kasus = 0;
static char penyangga[40000];

static void periksa(const char *s) {
    u128 c;
    int rc = jrg_urai_f128(s, strlen(s), &c);
    __float128 r = strtoflt128(s, NULL);
    u128 rb = bit_dari(r);
    kasus++;
    if (rc != 0 || (c != rb && !(adalah_nan(c) && adalah_nan(rb)))) {
        if (++beda <= 10) {
            char a[64], b[64];
            quadmath_snprintf(a, sizeof a, "%.40Qe", dari_bit(c));
            quadmath_snprintf(b, sizeof b, "%.40Qe", r);
            printf("BEDA %.80s: C %s (rc %d) acuan %s\n", s, a, rc, b);
        }
    }
}

/* Teks desimal TEPAT dari titik tengah a dan tetangga atasnya (a hingga, positif). */
static int tengah(u128 a, char *keluar) {
    u128 b = a + 1;
    if (((b >> 112) & 0x7fff) == 0x7fff) return 0;
    static char sa[20000], sb[20000];
    quadmath_snprintf(sa, sizeof sa, "%.16500Qf", dari_bit(a));
    quadmath_snprintf(sb, sizeof sb, "%.16500Qf", dari_bit(b));
    int la = (int)strlen(sa), lb = (int)strlen(sb);
    if (la != lb) return 0;     /* panjang bagian bulat beda: lewati, jarang */
    /* jumlahkan digit (titik di posisi sama), lalu bagi dua dengan satu digit tambahan */
    static char j[20002];
    int bawa = 0;
    for (int i = la - 1; i >= 0; i--) {
        if (sa[i] == '.') { j[i + 1] = '.'; continue; }
        int t = (sa[i] - '0') + (sb[i] - '0') + bawa;
        j[i + 1] = (char)('0' + t % 10); bawa = t / 10;
    }
    j[0] = (char)('0' + bawa);
    int n = la + 1, sisa = 0, k = 0;
    for (int i = 0; i < n; i++) {
        if (j[i] == '.') { keluar[k++] = '.'; continue; }
        int t = sisa * 10 + (j[i] - '0');
        keluar[k++] = (char)('0' + t / 2); sisa = t % 2;
    }
    keluar[k++] = sisa ? '5' : '0';
    while (k > 0 && keluar[k - 1] == '0') k--;
    keluar[k] = 0;
    return 1;
}

int main(int argc, char **argv) {
    long n = argc > 1 ? atol(argv[1]) : 100000;
    const char *tetap[] = { "0", "-0", "1", "1.5", "inf", "-INF", "nan", "1e4932", "1.18973149535723176508575932662800702e4932",
        "1.18973149535723176508575932662800703e4932", "6.475175119438025110924438958227646552e-4966",
        "3.2375875597190125554622194791138232761e-4966", "3.2375875597190125554622194791138232762e-4966", "1e-5000" };
    for (unsigned i = 0; i < sizeof tetap / sizeof *tetap; i++) periksa(tetap[i]);
    for (long i = 0; i < n; i++) {
        u128 b = acak128() & ~((u128)1 << 127);
        int jenis = (int)(i % 4);
        if (jenis < 2 && ((b >> 112) & 0x7fff) == 0x7fff) continue;
        if (jenis == 0) {
            quadmath_snprintf(penyangga, sizeof penyangga, "%.40Qe", dari_bit(b));
            periksa(penyangga);
        } else if (jenis == 1) {
            if (i % 64 != 1) b = (b & (((u128)1 << 112) - 1)) | ((u128)(16383 + acak() % 200 - 100) << 112);
            if (!tengah(b, penyangga)) continue;
            periksa(penyangga);
            size_t L = strlen(penyangga);
            strcpy(penyangga + L, "000000001");
            periksa(penyangga);
        } else {
            int pj = 1 + (int)(acak() % (acak() % 50 == 0 ? 300 : 40)), k = 0;
            for (int j = 0; j < pj; j++) penyangga[k++] = (char)('0' + acak() % 10);
            if (acak() % 2) { int t = (int)(acak() % pj); memmove(penyangga + t + 1, penyangga + t, (size_t)(k - t)); penyangga[t] = '.'; k++; }
            k += sprintf(penyangga + k, "e%d", (int)(acak() % 10000) - 5000);
            penyangga[k] = 0;
            periksa(penyangga);
        }
    }
    printf("%ld kasus urai f128, %ld beda\n", kasus, beda);
    return beda != 0;
}
