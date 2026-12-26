# -- Project information -----------------------------------------------------

project = "hsemulator"
author = "Morgan West"


# -- General configuration ---------------------------------------------------

extensions = [
    "myst_parser",
]

# Give headings anchors, so pages can link to sections
myst_heading_anchors = 3

exclude_patterns = ["_build"]


# -- HTML output -------------------------------------------------------------

html_theme = "furo"

html_theme_options = {
    "source_repository": "https://github.com/morganzwest/hsemulator",
    "source_branch": "main",
    "source_directory": "docs/",
}
