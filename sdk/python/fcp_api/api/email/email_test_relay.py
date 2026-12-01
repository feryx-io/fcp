from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ...client import AuthenticatedClient, Client
from ...types import Response, UNSET
from ... import errors

from ...models.error_response import ErrorResponse
from ...models.relay_test_request import RelayTestRequest
from ...models.relay_test_result import RelayTestResult
from typing import cast



def _get_kwargs(
    *,
    body: RelayTestRequest,

) -> dict[str, Any]:
    headers: dict[str, Any] = {}


    

    

    _kwargs: dict[str, Any] = {
        "method": "post",
        "url": "/api/v1/email/relay/test",
    }

    _kwargs["json"] = body.to_dict()

    headers["Content-Type"] = "application/json"

    _kwargs["headers"] = headers
    return _kwargs



def _parse_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> ErrorResponse | RelayTestResult:
    if response.status_code == 200:
        response_200 = RelayTestResult.from_dict(response.json())



        return response_200

    response_default = ErrorResponse.from_dict(response.json())



    return response_default



def _build_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> Response[ErrorResponse | RelayTestResult]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    *,
    client: AuthenticatedClient | Client,
    body: RelayTestRequest,

) -> Response[ErrorResponse | RelayTestResult]:
    """ POST /email/relay/test — a test email through the tenant's relay (its
    own, else the platform's), or the one given.

    Args:
        body (RelayTestRequest): Send a test email to `to`.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | RelayTestResult]
     """


    kwargs = _get_kwargs(
        body=body,

    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)

def sync(
    *,
    client: AuthenticatedClient | Client,
    body: RelayTestRequest,

) -> ErrorResponse | RelayTestResult | None:
    """ POST /email/relay/test — a test email through the tenant's relay (its
    own, else the platform's), or the one given.

    Args:
        body (RelayTestRequest): Send a test email to `to`.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | RelayTestResult
     """


    return sync_detailed(
        client=client,
body=body,

    ).parsed

async def asyncio_detailed(
    *,
    client: AuthenticatedClient | Client,
    body: RelayTestRequest,

) -> Response[ErrorResponse | RelayTestResult]:
    """ POST /email/relay/test — a test email through the tenant's relay (its
    own, else the platform's), or the one given.

    Args:
        body (RelayTestRequest): Send a test email to `to`.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | RelayTestResult]
     """


    kwargs = _get_kwargs(
        body=body,

    )

    response = await client.get_async_httpx_client().request(
        **kwargs
    )

    return _build_response(client=client, response=response)

async def asyncio(
    *,
    client: AuthenticatedClient | Client,
    body: RelayTestRequest,

) -> ErrorResponse | RelayTestResult | None:
    """ POST /email/relay/test — a test email through the tenant's relay (its
    own, else the platform's), or the one given.

    Args:
        body (RelayTestRequest): Send a test email to `to`.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | RelayTestResult
     """


    return (await asyncio_detailed(
        client=client,
body=body,

    )).parsed
