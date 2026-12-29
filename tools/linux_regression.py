"""Run a clean committed tree in an existing local Rust image, without network."""
import argparse
import hashlib
from pathlib import Path
import shutil
import subprocess as sp
import tempfile
import tomllib
import uuid


def cache(root):
    # Copy only locked public crates and their sparse-index entries. Never
    # mount the user's HOME, credentials, config or general registry cache.
    registry = Path.home()/'.cargo/registry'
    index = next((registry/'index').glob('index.crates.io-*'))
    dest = root/'cargo/registry'
    packages = tomllib.loads(Path('Cargo.lock').read_text())['package']
    files = {index/'config.json'}
    for pkg in packages:
        if 'source' not in pkg:
            continue
        name = pkg['name']
        prefix = str(len(name)) if len(name) < 3 else ('3/'+name[0] if len(name)==3 else name[:2]+'/'+name[2:4])
        files.add(index/'.cache'/prefix/name)
        archive = registry/'cache'/index.name/f"{name}-{pkg['version']}.crate"
        if archive.exists():
            if hashlib.sha256(archive.read_bytes()).hexdigest() != pkg['checksum']:
                raise ValueError(f'invalid cached archive: {name}')
            files.add(archive)
    for f in files:
        target = dest / f.relative_to(registry)
        target.parent.mkdir(exist_ok=True, parents=True)
        shutil.copyfile(f,target)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--image',default='rust:bookworm')
    p.add_argument('--package',action='store_true',help='also test and retain the Linux tarball')
    p.add_argument('--without-lints',action='store_true')
    args = p.parse_args()
    image = sp.check_output(['docker','image','inspect','--format','{{.Id}}',args.image],text=True).strip()
    revision = sp.check_output(['git','rev-parse','HEAD'],text=True).strip()
    sp.run(['git','diff','--quiet','HEAD','--','src','vendor','Cargo.toml','Cargo.lock','build.rs','tests','tools'],check=True)
    container = 'rush-test-'+uuid.uuid4().hex
    print('Linux isolated build',revision,image,flush=True)
    with tempfile.TemporaryDirectory(prefix='rush-linux-') as tmp:
        root = Path(tmp).resolve()
        cache(root)
        archive = sp.check_output(['git','archive',revision,'Cargo.toml','Cargo.lock','build.rs','LICENSE','README.md','src','vendor','tools','docs','tests'])
        sp.run(['tar','-xf','-','-C',root],input=archive,check=True)
        cmds = ['rustc -V', 'python3 -B tools/regression.py'+(' --without-lints' if args.without_lints else '')]
        if args.package:
            cmds.append('python3 -B tools/package.py --revision '+revision)
        try:
            sp.run(['docker','run','--pull=never','--rm','--init','--network=none','--cpus=2',
                    '--name',container,'-v',f'{root}:/work','-w','/work','-e','CARGO_HOME=/work/cargo',
                    '-e','CARGO_TARGET_DIR=/tmp/target',image,'sh','-ec',
                    'ln -s /tmp/target target; '+'; '.join(cmds)+
                    ('; cp -R /tmp/target/dist /work/out' if args.package else '')],check=True,timeout=1200)
        finally:
            # Only a timed-out container created with our unique name may remain.
            def remaining():
                return sp.check_output(['docker','ps','-aq','--filter','name=^/'+container+'$'],text=True).strip()
            if remaining():
                sp.run(['docker','rm','-f',container],check=True)
            assert not remaining()
        if args.package:
            dest = Path('target/dist')
            dest.mkdir(parents=True,exist_ok=True)
            tar, = (root/'out').glob('*.tar.gz')
            check = tar.with_name(tar.name+'.sha256')
            if hashlib.sha256(tar.read_bytes()).hexdigest() != check.read_text().split()[0]:
                raise ValueError('Linux checksum mismatch')
            for f in (tar,check):
                with (dest/f.name).open('xb') as out, f.open('rb') as src:
                    shutil.copyfileobj(src,out)
    assert not root.exists()
    print('PASS Linux container and isolated source/cache cleanup')


if __name__ == '__main__':
    main()
