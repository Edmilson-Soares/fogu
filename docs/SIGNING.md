# The signature of fogu.exe

**`fogu.exe` has no digital signature yet.** The workflow that signs it is ready and is off: it needs an account that only the owner of the project can ask for.

A signature says who published the file and that nobody changed it. It makes an antivirus and SmartScreen less suspicious, and it does not promise that they never stop a new version. The programs that `fogu build` makes are not signed by this: their author signs them.

## Who signs

[SignPath Foundation](https://signpath.org) signs open source projects for free. The certificate is in its name, and it decides if it accepts a project. [Its conditions](https://signpath.org/terms.html) include an open source license (Fôgu has the MIT license), a maintained project with releases, two-step authentication on GitHub and SignPath for everybody who can change the code, a page with the code signing policy, and a person who approves each release.

## To turn it on

1. The owner asks for it at [signpath.org/apply](https://signpath.org/apply), and turns on two-step authentication in both places.
2. In SignPath: a project `fogu`, connected to this repository, a signing policy `release-signing`, and an artifact configuration that signs the one file of the artifact:

```xml
<artifact-configuration xmlns="http://signpath.io/artifact-configuration/v1">
  <zip-file>
    <pe-file path="fogu.exe" product-name="Fôgu">
      <authenticode-sign/>
    </pe-file>
  </zip-file>
</artifact-configuration>
```

3. In the settings of this repository, under *Secrets and variables > Actions*: the secret `SIGNPATH_API_TOKEN` and the variable `SIGNPATH_ORGANIZATION_ID`.
4. The code signing policy, with the text and the roles that SignPath asks for, goes in the README and on the site, and what they say now about the missing signature goes away.

From then on the job `sign` of `.github/workflows/release.yml` sends `fogu.exe` after every test passed, waits up to five hours for the approval, checks that under the signature is the same executable, and makes the `.zip` and its SHA-256 again. If it fails, nothing is published.

It was not tried with a real account: the first release with it has to be a beta.
