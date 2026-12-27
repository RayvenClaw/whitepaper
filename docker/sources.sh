#!/bin/sh
# Lists where the source code of every package in the image can be had, in exactly the version that is in it. The
# Dockerfile runs this last, so the list is always that of the image. The GPL wants whoever gets a program to be able to
# get its source, also that of programs whitepaper only starts, and of the system below it.
set -eu
# apart from the pipe below, which would hide that it failed
packages=$(dpkg-query -W -f '${source:Package}\t${source:Version}\t${Maintainer}\n')
cat <<'END'
Source code of the other programs in this image

They come unchanged from Debian and, unless the image was built without it, Proxmox. Their licences are in
/usr/share/doc/*/copyright. Below stand the source package and version of each, and where its source code can be had
free of charge. With a Debian system, `debsnap NAME VERSION` (package devscripts) fetches it, too.

Where whitepaper's own source code is, `whitepaper --version` and Settings -> About say.

END
printf '%s\n' "$packages" | sort -u | while IFS="$(printf '\t')" read -r name version maintainer; do
	case $maintainer in
	*[Pp]roxmox*)
		case $name in
		*proxmox-backup*) where="https://git.proxmox.com/?p=proxmox-backup.git (the commit that bumps the version to $version)" ;;
		*) where="https://git.proxmox.com/ (the commit that bumps the version to $version)" ;;
		esac
		;;
	*) where="https://snapshot.debian.org/package/$name/$version/" ;;
	esac
	printf '%s %s\n    %s\n' "$name" "$version" "$where"
done
