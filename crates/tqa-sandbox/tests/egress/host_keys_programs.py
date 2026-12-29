"""The programs of SBX-C-029 (host_keys.py), in their own file to keep that one within the line limit."""

# SBX-C-029's run: what else in the Workstation opens a site, one line each. Go and wget send the owner's placeholder; the
# browser opens the site as any page, with no key, as a person or an agent does who looks at it. The last call is made
# with the shared key. HOST, NAME and SHARED are filled in.
OTHERS = r"""U=https://HOST:8443/echo
mkdir -p /tmp/keyed && cat > /tmp/keyed/main.go <<'EOF'
package main

import (
	"fmt"
	"net/http"
	"os"
	"time"
)

func main() {
	request, _ := http.NewRequest("GET", os.Args[1], nil)
	request.Header.Set("Authorization", "Bearer "+os.Getenv("NAME"))
	client := http.Client{Timeout: 20 * time.Second}
	answer, err := client.Do(request)
	if err != nil {
		fmt.Println("go error", err)
		return
	}
	fmt.Println("go", answer.StatusCode)
}
EOF
if command -v go >/dev/null; then
  GOPROXY=off GOFLAGS=-mod=mod timeout 120 go run /tmp/keyed/main.go "$U" 2>&1 | tail -1 | cut -c1-200
else
  echo "go missing"
fi
if out=$(wget -q --tries=1 --timeout=20 -O /dev/null --header="Authorization: Bearer $NAME" "$U" 2>&1); then
  echo "wget 200"
else
  echo "wget error $(printf '%s' "$out" | tr '\n' ' ' | cut -c1-200)"
fi
page=$(timeout 60 chromium --headless --no-sandbox --disable-gpu --user-data-dir=/tmp/keyed/profile \
  --dump-dom "$U" 2>/dev/null)
case $page in
  *"you sent"*) echo "chromium opened" ;;
  *ERR_CERT*|*"not private"*) echo "chromium error its certificate isn't trusted" ;;
  *) echo "chromium error $(printf '%s' "$page" | tr '\n' ' ' | cut -c1-200)" ;;
esac
shared=$(curl -sS --max-time 20 -o /dev/null -w '%{http_code}' -H "Authorization: Bearer $SHARED" "$U" 2>&1)
printf 'shared %s\n' "$shared"
"""
