#include "@ID@.h"

#include <stdlib.h>

struct @ID@ {
    size_t count;
};

@ID@ *@ID@_create(void) {
    @ID@ *self = calloc(1, sizeof *self);
    return self;   /* NULL if out of memory: the caller checks */
}

void @ID@_destroy(@ID@ *self) {
    free(self);   /* free(NULL) is fine */
}
