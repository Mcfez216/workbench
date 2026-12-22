#ifndef @UPPER@_H_
#define @UPPER@_H_

#include <stddef.h>

/* An opaque type: callers only ever hold a pointer to it. */
typedef struct @ID@ @ID@;

@ID@ *@ID@_create(void);
void @ID@_destroy(@ID@ *self);

#endif /* @UPPER@_H_ */
