import subprocess,sys,os
from concurrent.futures import ThreadPoolExecutor
exe,wait,n,par=sys.argv[1],sys.argv[2],int(sys.argv[3]),int(sys.argv[4])
def go(_):
    p=subprocess.run([exe,wait],capture_output=True,text=True,env={**os.environ,"FOGU_CORES":"4"})
    return p.returncode,p.stderr.count("not saved")
from collections import Counter
print(wait,"ms",Counter(ThreadPoolExecutor(par).map(go,range(n))))
