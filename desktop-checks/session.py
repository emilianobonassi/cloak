"""Execute one marimo document in a disposable, offline Linux guest."""
from html.parser import HTMLParser
import runpy
import json


class PlainText(HTMLParser):
    def handle_data(self, data):
        print(data, end="")


module = runpy.run_path("/work/notebook.py")
outputs, _ = module["app"].run()
for output in outputs:
    if output is None:
        continue
    if isinstance(output, dict) and all(type(v) in (int, float) for v in output.values()):
        print(json.dumps(output, ensure_ascii=False))
    elif hasattr(output, "_repr_html_"):
        parser = PlainText()
        parser.feed(output._repr_html_())
        parser.close()
        print()
    else:
        print(output)
