static long one(long x) { return x + missing_one; }
static long two(long x) { return x + missing_two; }
static long three(long x) { return x + missing_three; }
int main(void) { return (int)(one(1) + two(2)); }
