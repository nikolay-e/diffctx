from diffctx.tokens import print_token_summary


def test_the_summary_names_the_count_and_encoding_on_stderr(capsys):
    print_token_summary("hello world")
    err = capsys.readouterr().err
    assert "tokens (o200k_base)" in err and err.startswith("2 tokens")
