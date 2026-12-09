/*
===================================================================

POSIX (macOS): the WIN32 section above with pthreads, so -light and
-vis use every core. Inserted into common/threads.c by build-c-tools.sh.

===================================================================
*/

#if defined(__APPLE__) && !defined(USED)
#define	USED

#include <pthread.h>
#include <unistd.h>

int		numthreads = -1;
static pthread_mutex_t	crit = PTHREAD_MUTEX_INITIALIZER;
static int	enter;

void ThreadSetDefault (void)
{
	if (numthreads == -1)	// not set manually
	{
		numthreads = (int)sysconf (_SC_NPROCESSORS_ONLN);
		if (numthreads < 1 || numthreads > MAX_THREADS)
			numthreads = 1;
	}
	qprintf ("%i threads\n", numthreads);
}

void ThreadLock (void)
{
	if (!threaded)
		return;
	pthread_mutex_lock (&crit);
	if (enter)
		Error ("Recursive ThreadLock\n");
	enter = 1;
}

void ThreadUnlock (void)
{
	if (!threaded)
		return;
	if (!enter)
		Error ("ThreadUnlock without lock\n");
	enter = 0;
	pthread_mutex_unlock (&crit);
}

static void (*threadfunc) (int);

static void *ThreadEntry (void *arg)
{
	threadfunc ((int)(intptr_t)arg);
	return NULL;
}

void RunThreadsOn (int workcnt, qboolean showpacifier, void(*func)(int))
{
	pthread_t	handles[MAX_THREADS];
	pthread_attr_t	attr;
	int		i;
	int		start, end;

	start = I_FloatTime ();
	dispatch = 0;
	workcount = workcnt;
	oldf = -1;
	pacifier = showpacifier;
	threaded = qtrue;

	if (numthreads <= 1)
	{	// use same thread
		func (0);
	}
	else
	{
		threadfunc = func;
		pthread_attr_init (&attr);
		pthread_attr_setstacksize (&attr, 8 << 20);	// the Win32 threads ran deep recursions
		for (i=0 ; i<numthreads ; i++)
			if (pthread_create (&handles[i], &attr, ThreadEntry, (void *)(intptr_t)i))
				Error ("pthread_create failed");
		for (i=0 ; i<numthreads ; i++)
			pthread_join (handles[i], NULL);
		pthread_attr_destroy (&attr);
	}

	threaded = qfalse;
	end = I_FloatTime ();
	if (pacifier)
		_printf (" (%i)\n", end-start);
}

#endif

