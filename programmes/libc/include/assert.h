#ifdef NDEBUG
#define assert(x) ((void)0)
#else
_Noreturn void __assert_echec(const char *expr, const char *fichier, int ligne);
#define assert(x) ((x) ? (void)0 : __assert_echec(#x, __FILE__, __LINE__))
#endif
