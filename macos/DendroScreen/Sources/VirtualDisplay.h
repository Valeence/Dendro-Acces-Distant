#include <stdbool.h>
#include <stdint.h>

void * _Nullable DendroNewDisplay(uint32_t width, uint32_t height, double hz, uint32_t * _Nonnull displayID);
bool DendroSetSize(void * _Nonnull token, uint32_t width, uint32_t height, double hz);
void DendroDropDisplay(void * _Nonnull token);
