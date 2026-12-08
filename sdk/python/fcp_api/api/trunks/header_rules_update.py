from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ...client import AuthenticatedClient, Client
from ...types import Response, UNSET
from ... import errors

from ...models.error_response import ErrorResponse
from ...models.header_rule_request import HeaderRuleRequest
from ...models.header_rule_response import HeaderRuleResponse
from typing import cast



def _get_kwargs(
    id: str,
    *,
    body: HeaderRuleRequest,

) -> dict[str, Any]:
    headers: dict[str, Any] = {}


    

    

    _kwargs: dict[str, Any] = {
        "method": "put",
        "url": "/api/v1/system/header-rules/{id}".format(id=quote(str(id), safe=""),),
    }

    _kwargs["json"] = body.to_dict()

    headers["Content-Type"] = "application/json"

    _kwargs["headers"] = headers
    return _kwargs



def _parse_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> ErrorResponse | HeaderRuleResponse:
    if response.status_code == 200:
        response_200 = HeaderRuleResponse.from_dict(response.json())



        return response_200

    response_default = ErrorResponse.from_dict(response.json())



    return response_default



def _build_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> Response[ErrorResponse | HeaderRuleResponse]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    id: str,
    *,
    client: AuthenticatedClient | Client,
    body: HeaderRuleRequest,

) -> Response[ErrorResponse | HeaderRuleResponse]:
    """ PUT /api/v1/system/header-rules/{id} — replaces it whole. A rule a trunk
    names keeps its name (409): rename it once no trunk names it.

    Args:
        id (str):
        body (HeaderRuleRequest): A header rule, whole: a `PUT` replaces it.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | HeaderRuleResponse]
     """


    kwargs = _get_kwargs(
        id=id,
body=body,

    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)

def sync(
    id: str,
    *,
    client: AuthenticatedClient | Client,
    body: HeaderRuleRequest,

) -> ErrorResponse | HeaderRuleResponse | None:
    """ PUT /api/v1/system/header-rules/{id} — replaces it whole. A rule a trunk
    names keeps its name (409): rename it once no trunk names it.

    Args:
        id (str):
        body (HeaderRuleRequest): A header rule, whole: a `PUT` replaces it.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | HeaderRuleResponse
     """


    return sync_detailed(
        id=id,
client=client,
body=body,

    ).parsed

async def asyncio_detailed(
    id: str,
    *,
    client: AuthenticatedClient | Client,
    body: HeaderRuleRequest,

) -> Response[ErrorResponse | HeaderRuleResponse]:
    """ PUT /api/v1/system/header-rules/{id} — replaces it whole. A rule a trunk
    names keeps its name (409): rename it once no trunk names it.

    Args:
        id (str):
        body (HeaderRuleRequest): A header rule, whole: a `PUT` replaces it.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | HeaderRuleResponse]
     """


    kwargs = _get_kwargs(
        id=id,
body=body,

    )

    response = await client.get_async_httpx_client().request(
        **kwargs
    )

    return _build_response(client=client, response=response)

async def asyncio(
    id: str,
    *,
    client: AuthenticatedClient | Client,
    body: HeaderRuleRequest,

) -> ErrorResponse | HeaderRuleResponse | None:
    """ PUT /api/v1/system/header-rules/{id} — replaces it whole. A rule a trunk
    names keeps its name (409): rename it once no trunk names it.

    Args:
        id (str):
        body (HeaderRuleRequest): A header rule, whole: a `PUT` replaces it.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | HeaderRuleResponse
     """


    return (await asyncio_detailed(
        id=id,
client=client,
body=body,

    )).parsed
