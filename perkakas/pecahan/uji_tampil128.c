/* Uji tampil `f128` (`jrg_tampil_f128`): (1) jalur Burger-Dybvig yang sama atas `f64` sama persis dengan Ryu;
 * (2) `f128` bolak-balik lewat `strtoflt128`, terpendek (satu digit kurang tidak bolak-balik) dan terdekat
 * (tetangga digit terakhir yang juga bolak-balik tidak lebih dekat — dibanding TEPAT). Lewat uji_tampil128.sh.
 * Batas inklusif (mantisa genap) mutan setara di sini: titik tengah selalu lebih panjang dari nilai tepatnya. */
#include <quadmath.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef unsigned __int128 u128;
unsigned long long jrg_tampil_f128(u128 bit, char *p);
unsigned long long jrg_tampil_f64(double v, char *p);
unsigned long long jrg_tampil_f64_bd(double v, char *p);
unsigned long long jrg_tampil_f32(float v, char *p);
unsigned long long jrg_tampil_f32_bd(float v, char *p);

static unsigned long long st = 0x2545f4914f6cdd1dULL;
static unsigned long long acak(void) { st ^= st << 13; st ^= st >> 7; st ^= st << 17; return st; }
static u128 bit_dari(__float128 q) { u128 b; memcpy(&b, &q, 16); return b; }
static __float128 dari_bit(u128 b) { __float128 q; memcpy(&q, &b, 16); return q; }
static long beda = 0;
static char a[6000], b[6000];

static void lapor(const char *apa, const char *s, u128 x) {
    if (++beda <= 10)
        printf("BEDA %s: %.120s (bit %016llx%016llx)\n", apa, s, (unsigned long long)(x >> 64), (unsigned long long)x);
}

/* Desimal posisional tak bertanda → (digit tanpa nol depan/belakang, e10) dengan nilai = digit·10^e10. */
static int dg_dari(const char *s, char *dg, int *e10) {
    int L = 0, titik = -1;
    if (*s == '-') s++;
    for (int i = 0; s[i]; i++) { if (s[i] == '.') titik = L; else dg[L++] = s[i]; }
    if (titik < 0) titik = L;
    int awal = 0;
    while (awal < L - 1 && dg[awal] == '0') awal++;
    memmove(dg, dg + awal, (size_t)(L - awal));
    L -= awal; titik -= awal;
    int e = titik - L;
    while (L > 1 && dg[L - 1] == '0') { L--; e++; }
    dg[L] = 0;
    *e10 = e;
    return L;
}

static __float128 dari_dg(const char *dg, int e10) {
    char t[200];
    snprintf(t, sizeof t, "%se%d", dg, e10);
    return strtoflt128(t, NULL);
}

/* Bandingkan dua desimal (digit, e10) tepat: -1/0/1. */
static int banding_dg(const char *x, int ex, const char *y, int ey) {
    int lx = (int)strlen(x), ly = (int)strlen(y);
    if (x[0] == '0' && lx == 1) return (y[0] == '0' && ly == 1) ? 0 : -1;
    if (y[0] == '0' && ly == 1) return 1;
    int mx = lx + ex, my = ly + ey;              /* posisi digit teratas */
    if (mx != my) return mx > my ? 1 : -1;
    for (int i = 0; i < lx || i < ly; i++) {
        char cx = i < lx ? x[i] : '0', cy = i < ly ? y[i] : '0';
        if (cx != cy) return cx > cy ? 1 : -1;
    }
    return 0;
}

static char tepat[20000], dgv[20000];

static void periksa_f128(u128 x) {
    int L = (int)jrg_tampil_f128(x, a);
    a[L] = 0;
    __float128 v = dari_bit(x), av = __builtin_fabsq(v);
    __float128 balik = strtoflt128(a, NULL);
    if (bit_dari(balik) != x) { lapor("tidak bolak-balik", a, x); return; }
    char *titik = strchr(a, '.');
    if (titik && strcmp(titik, ".0") == 0) return;      /* bulat: ditulis tepat, panjang boleh */
    static char dg[6000];      /* dg_dari menampung semua digit (termasuk nol depan) sebelum dibuang */
    int e10, nd = dg_dari(a, dg, &e10);
    if (nd > 1) {
        char d2[101];
        memcpy(d2, dg, (size_t)(nd - 1)); d2[nd - 1] = 0;
        __float128 turun = dari_dg(d2, e10 + 1);
        int k = nd - 2;
        while (k >= 0 && d2[k] == '9') d2[k--] = '0';
        char d3[102];
        if (k < 0) { d3[0] = '1'; memcpy(d3 + 1, d2, (size_t)nd); } else { d2[k]++; strcpy(d3, d2); }
        if (turun == av || dari_dg(d3, e10 + 1) == av) lapor("bukan terpendek", a, x);
    }
    quadmath_snprintf(tepat, sizeof tepat, "%.16500Qf", av);
    int ev, nv = dg_dari(tepat, dgv, &ev);
    (void)nv;
    for (int arah = -1; arah <= 1; arah += 2) {
        int last = dg[nd - 1] - '0' + arah;
        if (last < 0 || last > 9) continue;
        char d4[100];
        strcpy(d4, dg);
        d4[nd - 1] = (char)('0' + last);
        if (dari_dg(d4, e10) != av) continue;
        /* titik tengah: digit terkecil dari pasangan, lalu '5' */
        char m[102];
        strcpy(m, arah < 0 ? d4 : dg);
        m[nd] = '5'; m[nd + 1] = 0;
        int c = banding_dg(dgv, ev, m, e10 - 1);       /* nilai lawan titik tengah */
        int kami_atas = arah < 0;                       /* kandidat kami di sisi atas titik tengah */
        if ((kami_atas && c < 0) || (!kami_atas && c > 0)) lapor("tetangga lebih dekat", a, x);
        if (c == 0 && !kami_atas) lapor("seri tepat tidak ke atas", a, x);
    }
}

int main(int argc, char **argv) {
    long n = argc > 1 ? atol(argv[1]) : 100000;
    for (long i = 0; i < n; i++) {
        unsigned long long u = acak();
        if (i % 3 == 0) u = (u & 0x800fffffffffffffULL) | ((unsigned long long)(1023 + acak() % 120 - 60) << 52);
        double d;
        memcpy(&d, &u, 8);
        int la = (int)jrg_tampil_f64(d, a), lb = (int)jrg_tampil_f64_bd(d, b);
        if (la != lb || memcmp(a, b, (size_t)la)) { a[la] = 0; lapor("f64 Ryu lawan Burger-Dybvig", a, u); }
    }
    /* terarah: pangkat dua (batas bawah rapat) dan mantisa berbit sedikit (batas tepat di desimal pendek) */
    for (int be = 1; be < 2047; be++) {
        for (unsigned long long k = 0; k < 64; k++) {
            unsigned long long ekor = k < 32 ? k : (0xfffffffffffffULL ^ (k - 32)), u = ((unsigned long long)be << 52) | ekor;
            double d;
            memcpy(&d, &u, 8);
            int la = (int)jrg_tampil_f64(d, a), lb = (int)jrg_tampil_f64_bd(d, b);
            if (la != lb || memcmp(a, b, (size_t)la)) { a[la] = 0; lapor("f64 terarah Ryu lawan Burger-Dybvig", a, u); }
        }
    }
    /* f32: tiap eksponen, mantisa acak dan berbit sedikit — batas inklusif (mantisa genap) sering kena di sini */
    for (unsigned be = 0; be < 255; be++) {
        for (unsigned k = 0; k < 4096; k++) {
            unsigned ekor = k < 1024 ? k : k < 2048 ? (0x7fffffu ^ (k - 1024)) : (unsigned)acak() & 0x7fffff, u = (be << 23) | ekor;
            float f;
            memcpy(&f, &u, 4);
            int la = (int)jrg_tampil_f32(f, a), lb = (int)jrg_tampil_f32_bd(f, b);
            if (la != lb || memcmp(a, b, (size_t)la)) { a[la] = 0; lapor("f32 Ryu lawan Burger-Dybvig", a, u); }
        }
    }
    for (int be = 0; be < 0x7fff; be += 1) {
        periksa_f128((u128)be << 112);
        if (be % 7 == 0) periksa_f128(((u128)be << 112) | 1);
    }
    u128 tetap[] = { 0, (u128)1, ((u128)1 << 112), ((u128)0x7ffe << 112) | (((u128)1 << 112) - 1),
                     (u128)0x3fff << 112, ((u128)0x3fff << 112) | 1, ((u128)0x3ffe << 112) | (((u128)1 << 112) - 1) };
    for (unsigned i = 0; i < sizeof tetap / sizeof *tetap; i++) periksa_f128(tetap[i]);
    for (long i = 0; i < n; i++) {
        u128 x = ((u128)acak() << 64) | acak();
        if (i % 3 == 0) x = (x & ~((u128)0x7fff << 112)) | ((u128)(16383 + acak() % 240 - 120) << 112);
        if (((x >> 112) & 0x7fff) == 0x7fff) continue;
        periksa_f128(x);
    }
    printf("%ld f64 Burger-Dybvig lawan Ryu + %ld f128, %ld beda\n", n, n, beda);
    return beda != 0;
}
