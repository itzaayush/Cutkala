#!/usr/bin/env bash
# Put the Gradle this build is made with on the workflow's PATH. The runner's own is newer than the
# Android plugin 8.13 works with.
set -euo pipefail
version=8.14.3
sum=bd71102213493060956ec229d946beee57158dbd89d0e62b91bca0fa2c5f3531
cd "$RUNNER_TEMP"
curl -fsSL --retry 3 -o gradle.zip "https://services.gradle.org/distributions/gradle-$version-bin.zip"
echo "$sum  gradle.zip" | sha256sum -c -
unzip -q gradle.zip
echo "$RUNNER_TEMP/gradle-$version/bin" >> "$GITHUB_PATH"
