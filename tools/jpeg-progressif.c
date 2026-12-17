// jpeg-progressif ENTREE SORTIE : réécrit une image en JPEG progressif avec ImageIO (macOS), pour les fichiers
// d'essai de la bibliothèque medias (tools/medias-essais.py le compile dans build/).
#include <CoreFoundation/CoreFoundation.h>
#include <ImageIO/ImageIO.h>
#include <string.h>

static CFURLRef url(const char *p) {
    return CFURLCreateFromFileSystemRepresentation(NULL, (const UInt8 *)p, (CFIndex)strlen(p), false);
}

int main(int argc, char **argv) {
    if (argc != 3) return 2;
    CGImageSourceRef src = CGImageSourceCreateWithURL(url(argv[1]), NULL);
    if (!src) return 1;
    CGImageRef im = CGImageSourceCreateImageAtIndex(src, 0, NULL);
    if (!im) return 1;
    CGImageDestinationRef dst = CGImageDestinationCreateWithURL(url(argv[2]), CFSTR("public.jpeg"), 1, NULL);
    if (!dst) return 1;
    CFMutableDictionaryRef jfif = CFDictionaryCreateMutable(NULL, 0, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
    CFDictionarySetValue(jfif, kCGImagePropertyJFIFIsProgressive, kCFBooleanTrue);
    CFMutableDictionaryRef props = CFDictionaryCreateMutable(NULL, 0, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
    CFDictionarySetValue(props, kCGImagePropertyJFIFDictionary, jfif);
    float q = 0.85f;
    CFNumberRef qn = CFNumberCreate(NULL, kCFNumberFloatType, &q);
    CFDictionarySetValue(props, kCGImageDestinationLossyCompressionQuality, qn);
    CGImageDestinationAddImage(dst, im, props);
    return CGImageDestinationFinalize(dst) ? 0 : 1;
}
