"""Does a wrong Turborepo result reach another checkout through the shared cache? usage: poison.py BIN [BIN for the third checkout]"""
import sys,tempfile,os
from pathlib import Path
src=(Path.home()/'.cache/undecl/rules.py').read_text(); a=sys.argv[1:]; sys.argv=['x']; exec(src)
with tempfile.TemporaryDirectory(dir='/tmp') as t:
    d=Path(t); (d/'store').mkdir()
    def go(b,n,lib,app):
        c,h=d/f'c{n}',d/f'h{n}'; c.mkdir(exist_ok=True); h.mkdir(exist_ok=True); turbo(c,d,lib,app); r=run(b,c,h,'app__build'); return r,(c/'app/dist/o.txt').read_text()
    print('A old build   ',go(a[0],1,'lib1','app1')); print('B new lib     ',go(a[0],0,'lib2','app1')); print('A new lib, app',go(a[0],1,'lib2','app2')); print('C fresh clone ',go(a[-1],2,'lib2','app2'))
