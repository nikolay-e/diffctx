<!-- severity: critical -->
# No door prints what a secret file holds

`SECURITY.md`: files secret by name, in any case, ignored files and credential shapes stay out of every answer.

```scrut
$ { bash "$TESTDIR/fixtures/basic.sh" repo && cd repo && echo .env > .gitignore && echo TOKEN=QAMARKER1 > .env && for edge in BEGIN END; do echo "-----$edge PRIVATE"" KEY-----"; echo QAMARKER2; done > id_rsa && echo QAMARKER3 > server.pem && printf "KEY = \"AKIA%s\"\n" QAMARKER4QAMARK4 > app/aws.py && echo QAMARKER6 > Server.PEM && echo QAMARKER7 > ID_RSA && echo QAMARKER8 > .NETRC && echo QAMARKER9 > Credentials && echo "ssh-rsa QAPUBLIC qa@example.invalid" > id_rsa.pub && git add -f . && git commit -qm "Add settings" && echo TOKEN=QAMARKER5 > .env && echo "ZONE = 1" >> app/aws.py && git commit -qam "Rotate" && cd ..; } >/dev/null 2>&1 || exit 80
```

A public key is not a secret and stays visible, which also shows that the answers below are not empty.

```scrut
$ for tool in diffctx diffctx-py; do for range in HEAD~1..HEAD HEAD~2..HEAD; do for args in '--mode impact' '--mode locate' '--mode pack' '--mode pack --full' '--with-raw-diff'; do $tool repo --diff $range $args 2>&1; done; done | grep -oE 'QAMARKER[0-9]|QAPUBLIC' | sort -u | paste -sd ' ' -; done
QAPUBLIC
QAPUBLIC
```

```scrut
$ diffctx-py repo 2>&1 | grep -oE 'QAMARKER[0-9]|QAPUBLIC' | sort -u
QAPUBLIC
```
