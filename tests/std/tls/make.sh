#!/bin/sh
# Makes the authority and the certificates of tests/std/tls.fg again, with openssl: the result is
# certs.fg. They are valid until 2099, but `expired`. The keys are only for these tests.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
dir=$(mktemp -d)
cd "$dir"
for name in root middle leaf; do openssl ecparam -name prime256v1 -genkey -noout | openssl pkcs8 -topk8 -nocrypt -out $name.key; done
openssl genrsa 2048 2>/dev/null | openssl pkcs8 -topk8 -nocrypt -out rsa.key
cat > ca.cnf <<'END'
[ca]
default_ca = own
[own]
dir = .
new_certs_dir = .
database = index
serial = serial
unique_subject = no
default_md = sha256
policy = any
[any]
countryName = optional
organizationName = optional
commonName = supplied
[req]
distinguished_name = unused
prompt = no
[unused]
commonName = unused
[authority]
basicConstraints = critical, CA:TRUE
keyUsage = critical, keyCertSign, cRLSign
[localhost]
subjectAltName = DNS:localhost, DNS:*.test.example, IP:127.0.0.1
[other]
subjectAltName = DNS:other.example
[client]
subjectAltName = DNS:client
extendedKeyUsage = clientAuth
END
: > index
echo 1000 > serial
# make <name> <key> <subject> <extensions> <signed by> <from> <to>
make() {
    openssl req -new -config ca.cnf -key "$2.key" -out "$1.csr"
    signer="-cert $5.pem -keyfile $5.key"
    [ "$5" = self ] && signer="-selfsign -keyfile $2.key"
    openssl ca -batch -notext -subj "$3" -config ca.cnf -extensions "$4" $signer -startdate "$6" -enddate "$7" -in "$1.csr" -out "$1.pem" 2>log || { cat log >&2; exit 1; }
}
from=20200101000000Z
to=20990101000000Z
make root root "/C=PT/O=Fogu tests/CN=Fogu root" authority self $from $to
make middle middle "/C=PT/O=Fogu tests/CN=Fogu middle" authority root $from $to
make server leaf "/C=PT/O=Fogu tests/CN=localhost" localhost middle $from $to
make rsa rsa "/CN=localhost" localhost root $from $to
make expired leaf "/CN=localhost" localhost root $from 20210101000000Z
make other leaf "/CN=other.example" other root $from $to
make client leaf "/CN=Ana" client root $from $to
cat middle.pem >> server.pem
text() { awk '{ printf "%s\\n", $0 }' "$1"; }
{
    echo "// Made by make.sh: an authority only for the tests, and what it signed."
    for name in root server rsa expired other client; do
        printf '%s\n' "export const $name = \"$(text $name.pem)\""
    done
    printf '%s\n' "export const key = \"$(text leaf.key)\""
    printf '%s\n' "export const rsaKey = \"$(text rsa.key)\""
} > "$here/certs.fg"
rm -rf "$dir"
