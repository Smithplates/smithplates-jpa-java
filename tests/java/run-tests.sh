#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

fixture=tests/sql-entities
cargo run --quiet --locked -- --settings "$PWD/$fixture/settings.json" --output "$work/out" \
  < "$fixture/model.json"
diff -ru "$fixture/expected" "$work/out"

api=${JAKARTA_PERSISTENCE_API_JAR:-}
if [[ -z "$api" ]]; then
  api="$work/jakarta.persistence-api-3.2.0.jar"
  curl --fail --silent --show-error --retry 3 --output "$api" \
    https://repo.maven.apache.org/maven2/jakarta/persistence/jakarta.persistence-api/3.2.0/jakarta.persistence-api-3.2.0.jar
fi
sha=be8a26b0e75c84c1b7600f759256fbc68d60333d89ec0ce3f784fc3ffa09aa8c
printf '%s  %s\n' "$sha" "$api" | sha256sum --check

shopt -s globstar
javac --release 17 -Xlint:all -Werror -cp "$api" -d "$work/classes" \
  "$work"/out/src/**/*.java tests/java/Check.java
java -ea -cp "$work/classes:$api" generated.example.accounts.Check
